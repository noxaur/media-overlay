//! `GpuCanvas`: overlay-draw's `Canvas` recorded for the GPU.
//!
//! The semantics are Core Graphics': `set_alpha`
//! multiplies, a blend applies where the shape is (`DestinationIn` also clears the rest of the clip), a
//! layer starts from alpha 1, normal blending and no shadow and is composited with the state outside it,
//! a blur's radius is its standard deviation and a shadow's blur twice its standard deviation, and shadow
//! offsets are in points that don't turn with the transform.
//!
//! What differs is where the work happens. Paths are flattened and cut into cells on the CPU (`cells`);
//! coverage, clips, paints and blends are worked out per pixel on the GPU in one pass per target. Layers,
//! blurs and kept pictures are textures. Nothing is drawn until the frame is encoded.

use std::rc::Rc;

use overlay_core::geom::{pt, Point, Rect};
use overlay_draw::{
    Affine, BlendMode, Canvas, Color, FillRule, Font, FontFamily, Image, Material, Paint, Path, PathEl, Shadow, Stop, StrokeStyle,
    TextMetrics,
};
use crate::flatten::{flatten, max_scale, Poly};
use crate::irect::IRect;
use crate::stroke::stroke;

use crate::cache::{Picture, Resources};
use crate::cells::{self, Grid, CELL_H, CELL_W};
use crate::device::SamplerKind;
use crate::frame::{Cmd, DrawRec, Inst, PaintKind, Recording, Sampled, NONE};
use crate::mem::Texture;
use crate::pipes::FillBlend;

/// Where recording time goes, with `MO_FRAME_STATS`: flattening and stroking, and cutting into cells.
pub(crate) mod prof {
    use std::cell::Cell;
    thread_local! {
        pub static ON: bool = std::env::var_os("MO_FRAME_STATS").is_some();
        pub static FLATTEN: Cell<f64> = const { Cell::new(0.0) };
        pub static BIN: Cell<f64> = const { Cell::new(0.0) };
    }
    pub fn time<R>(which: &'static std::thread::LocalKey<Cell<f64>>, f: impl FnOnce() -> R) -> R {
        if !ON.with(|o| *o) {
            return f();
        }
        let t = std::time::Instant::now();
        let r = f();
        which.with(|c| c.set(c.get() + t.elapsed().as_secs_f64() * 1000.0));
        r
    }
    pub fn take() -> (f64, f64) {
        (FLATTEN.with(|c| c.replace(0.0)), BIN.with(|c| c.replace(0.0)))
    }
}

/// How far a flattened curve may stray from the true one, in device pixels.
const TOLERANCE: f64 = 0.15;

/// The clip masks in force: each a binned path's grid (see `cells`), written to the frame's words the
/// first time a draw needs them.
struct ClipList {
    entries: Vec<[u32; 6]>,
    words: std::cell::Cell<Option<u32>>,
}

#[derive(Clone)]
struct Clip {
    rect: IRect,
    masks: Rc<ClipList>,
    /// What the masks are (their shapes and placement), hashed: the same from frame to frame.
    print: u64,
}

impl Clip {
    fn new(rect: IRect) -> Clip {
        Clip { rect, masks: Rc::new(ClipList { entries: Vec::new(), words: std::cell::Cell::new(None) }), print: 0 }
    }

    fn with(&self, rect: IRect, entry: [u32; 6], print: u64) -> Clip {
        let mut entries = self.masks.entries.clone();
        entries.push(entry);
        Clip { rect, masks: Rc::new(ClipList { entries, words: std::cell::Cell::new(None) }), print: mix(self.print, print) }
    }
}

fn path_print(p: &Path, t: &Affine, rule: FillRule) -> u64 {
    let mut h = mix(0x51A9_u64, rule as u64);
    for v in [t.a, t.b, t.c, t.d, t.tx, t.ty] {
        h = mix(h, v.to_bits());
    }
    for e in &p.els {
        let (tag, pts): (u64, [Option<Point>; 3]) = match *e {
            PathEl::MoveTo(a) => (1, [Some(a), None, None]),
            PathEl::LineTo(a) => (2, [Some(a), None, None]),
            PathEl::QuadTo(a, b) => (3, [Some(a), Some(b), None]),
            PathEl::CubicTo(a, b, c) => (4, [Some(a), Some(b), Some(c)]),
            PathEl::Close => (5, [None, None, None]),
        };
        h = mix(h, tag);
        for q in pts.into_iter().flatten() {
            h = mix(mix(h, q.x.to_bits()), q.y.to_bits());
        }
    }
    h
}

#[derive(Clone)]
struct State {
    ctm: Affine,
    alpha: f64,
    blend: BlendMode,
    shadow: Option<Shadow>,
    clip: Clip,
}

/// An open layer: where the state stack stood, and how to composite it when it ends.
struct Frame {
    depth: usize,
    alpha: f64,
    blend: BlendMode,
    shadow: Option<Shadow>,
}

/// Where drawing lands: a texture covering `rect` of device space.
#[derive(Clone)]
struct Target {
    tex: Rc<Texture>,
    rect: IRect,
}

impl Target {
    fn origin(&self) -> (i32, i32) {
        (self.rect.x0, self.rect.y0)
    }
}

/// What a canvas needs to draw a snapshot in a submission of its own.
pub(crate) struct Side<'a> {
    pub pipes: &'a crate::pipes::Pipes,
    pub enc: &'a mut Option<crate::frame::Encoder>,
}

pub struct GpuCanvas<'a> {
    rec: &'a mut Recording,
    res: &'a mut Resources,
    side: Option<Side<'a>>,
    scale: f64,
    state: State,
    stack: Vec<State>,
    frames: Vec<Frame>,
    targets: Vec<Target>,
    /// Everything drawn so far, hashed: two recordings with the same print draw the same pixels.
    print: u64,
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0100_0000_01B3).rotate_left(23)
}

fn premul(c: Color, alpha: f64) -> [f32; 4] {
    let a = (c.a * alpha).clamp(0.0, 1.0) as f32;
    [c.r.clamp(0.0, 1.0) as f32 * a, c.g.clamp(0.0, 1.0) as f32 * a, c.b.clamp(0.0, 1.0) as f32 * a, a]
}

fn inverse(t: &Affine) -> ([f32; 4], [f32; 4]) {
    let i = t.invert().unwrap_or(Affine::IDENTITY);
    ([i.a as f32, i.b as f32, i.c as f32, i.d as f32], [i.tx as f32, i.ty as f32, 0.0, 0.0])
}

/// What to draw with: the draw record's paint fields and the texture it samples.
struct PaintSpec {
    rec: DrawRec,
    tex: Option<Sampled>,
}

impl<'a> GpuCanvas<'a> {
    /// A canvas drawing into `target`, whose pixels cover `rect` of device space, at `scale` pixels per
    /// point. `ctm` maps points to device pixels. The target is cleared first.
    pub(crate) fn new(rec: &'a mut Recording, res: &'a mut Resources, target: Rc<Texture>, rect: IRect, scale: f64, ctm: Affine) -> GpuCanvas<'a> {
        rec.clear(&target, (rect.x0, rect.y0));
        GpuCanvas {
            rec,
            res,
            side: None,
            scale,
            state: State { ctm, alpha: 1.0, blend: BlendMode::Normal, shadow: None, clip: Clip::new(rect) },
            stack: Vec::new(),
            frames: Vec::new(),
            targets: vec![Target { tex: target, rect }],
            print: 0xCBF2_9CE4_8422_2325,
        }
    }

    /// Lets `snapshot` work: it draws in a submission of its own, run there and then.
    pub(crate) fn with_side(mut self, side: Side<'a>) -> Self {
        self.side = Some(side);
        self
    }

    /// Narrows what may be drawn on (a layer's content area, inside its transparent border).
    pub(crate) fn limit(&mut self, rect: IRect) {
        self.state.clip.rect = self.state.clip.rect.intersect(&rect);
    }

    pub(crate) fn print(&self) -> u64 {
        self.print
    }

    fn note(&mut self, v: u64) {
        self.print = mix(self.print, v);
    }

    fn note_f(&mut self, v: f64) {
        self.note(v.to_bits());
    }

    fn note_state(&mut self) {
        let s = &self.state;
        let mut h = self.print;
        for v in [s.ctm.a, s.ctm.b, s.ctm.c, s.ctm.d, s.ctm.tx, s.ctm.ty, s.alpha] {
            h = mix(h, v.to_bits());
        }
        h = mix(h, s.blend as u64);
        if let Some(sh) = s.shadow {
            for v in [sh.offset.0, sh.offset.1, sh.blur, sh.color.r, sh.color.g, sh.color.b, sh.color.a] {
                h = mix(h, v.to_bits());
            }
        }
        h = mix(h, ((s.clip.rect.x0 as u64) << 32) ^ (s.clip.rect.y0 as u32 as u64));
        h = mix(h, ((s.clip.rect.x1 as u64) << 32) ^ (s.clip.rect.y1 as u32 as u64));
        h = mix(h, s.clip.print);
        self.print = h;
    }

    fn note_path(&mut self, p: &Path) {
        let mut h = self.print;
        for e in &p.els {
            let (tag, pts): (u64, [Option<Point>; 3]) = match *e {
                PathEl::MoveTo(a) => (1, [Some(a), None, None]),
                PathEl::LineTo(a) => (2, [Some(a), None, None]),
                PathEl::QuadTo(a, b) => (3, [Some(a), Some(b), None]),
                PathEl::CubicTo(a, b, c) => (4, [Some(a), Some(b), Some(c)]),
                PathEl::Close => (5, [None, None, None]),
            };
            h = mix(h, tag);
            for q in pts.into_iter().flatten() {
                h = mix(mix(h, q.x.to_bits()), q.y.to_bits());
            }
        }
        self.print = h;
    }

    fn note_stops(&mut self, stops: &[Stop]) {
        for s in stops {
            for v in [s.offset, s.color.r, s.color.g, s.color.b, s.color.a] {
                self.note_f(v);
            }
        }
    }

    fn note_paint(&mut self, paint: &Paint) {
        match paint {
            Paint::Solid(c) => {
                self.note(11);
                for v in [c.r, c.g, c.b, c.a] {
                    self.note_f(v);
                }
            }
            Paint::Linear { start, end, stops } => {
                self.note(12);
                for v in [start.x, start.y, end.x, end.y] {
                    self.note_f(v);
                }
                self.note_stops(stops);
            }
            Paint::Radial { center, start_radius, end_radius, stops } => {
                self.note(13);
                for v in [center.x, center.y, *start_radius, *end_radius] {
                    self.note_f(v);
                }
                self.note_stops(stops);
            }
            Paint::Conic { center, angle, stops } => {
                self.note(14);
                for v in [center.x, center.y, *angle] {
                    self.note_f(v);
                }
                self.note_stops(stops);
            }
            Paint::Custom(c) => {
                self.note(15);
                // A shader that can't name its output is new every time.
                let k = c.0.key().unwrap_or_else(|| self.print.wrapping_add(Rc::as_ptr(&c.0) as *const u8 as u64).wrapping_mul(31));
                self.note(k);
            }
        }
    }

    fn target(&self) -> &Target {
        self.targets.last().expect("a target")
    }

    // MARK: paints

    fn stops(&mut self, stops: &[Stop]) -> (u32, u32) {
        let off = self.rec.data.words.len() as u32;
        for s in stops {
            let c = s.color;
            for v in [s.offset, c.r.clamp(0.0, 1.0), c.g.clamp(0.0, 1.0), c.b.clamp(0.0, 1.0), c.a.clamp(0.0, 1.0)] {
                self.rec.data.word_f(v as f32);
            }
        }
        (off, stops.len() as u32)
    }

    fn paint_spec(&mut self, paint: &Paint, ctm: &Affine, alpha: f64) -> Option<PaintSpec> {
        let alpha = alpha.clamp(0.0, 1.0);
        let mut r = DrawRec::default();
        let solid = |c: Color| PaintSpec { rec: DrawRec { color: premul(c, alpha), ..DrawRec::default() }, tex: None };
        let (m0, m1) = inverse(ctm);
        r.m0 = m0;
        r.m1 = m1;
        r.color = [0.0, 0.0, 0.0, alpha as f32];
        match paint {
            Paint::Solid(c) => return Some(solid(*c)),
            Paint::Linear { start, end, stops } => {
                let (dx, dy) = (end.x - start.x, end.y - start.y);
                let l2 = dx * dx + dy * dy;
                if l2 < 1e-18 {
                    return Some(solid(stops.last().map(|s| s.color).unwrap_or(Color::CLEAR)));
                }
                r.p = [start.x as f32, start.y as f32, (dx / l2) as f32, (dy / l2) as f32];
                let (off, n) = self.stops(stops);
                r.k = [PaintKind::Linear as u32, 0, off, n];
            }
            Paint::Radial { center, start_radius, end_radius, stops } => {
                let dr = end_radius - start_radius;
                let inv = if dr.abs() < 1e-12 { 1e12 } else { 1.0 / dr };
                r.p = [center.x as f32, center.y as f32, *start_radius as f32, inv as f32];
                let (off, n) = self.stops(stops);
                r.k = [PaintKind::Radial as u32, 0, off, n];
            }
            Paint::Conic { center, angle, stops } => {
                r.p = [center.x as f32, center.y as f32, angle.rem_euclid(std::f64::consts::TAU) as f32, 0.0];
                let (off, n) = self.stops(stops);
                r.k = [PaintKind::Conic as u32, 0, off, n];
            }
            Paint::Custom(c) => match c.0.material() {
                Some(Material::Vinyl(v)) => {
                    r.k = [PaintKind::Vinyl as u32, 0, 0, 0];
                    r.c[2] = self.vinyl(&v);
                }
                // Drawn by `dream` in a pass of its own, never as a plain paint.
                Some(Material::Dream(_)) | None => return None,
            },
        }
        Some(PaintSpec { rec: r, tex: None })
    }

    /// Writes a vinyl material's parameters (and its table, once per frame) to the words.
    fn vinyl(&mut self, v: &overlay_draw::VinylMaterial) -> u32 {
        let words = &mut self.rec.data.words;
        let table = *self.res.tables.entry(v.table_id).or_insert_with(|| {
            let at = words.len() as u32;
            words.extend(v.sums.iter().map(|f| f.to_bits()));
            at
        });
        let off = words.len() as u32;
        let n = (v.sums.len() / overlay_draw::VINYL_CHANNELS) as u32;
        words.push(table);
        words.push(n);
        let f = [
            v.per_pt,
            v.radius,
            v.platter_radius,
            v.light_color[0],
            v.light_color[1],
            v.light_color[2],
            v.ambient,
            v.intensity,
        ];
        words.extend(f.iter().map(|x| x.to_bits()));
        words.push(v.picture as u32);
        let g = [v.gloss_at[0], v.gloss_at[1], v.gloss, v.half[0], v.half[1], v.half_dir[0], v.half_dir[1], v.light_dir[0], v.light_dir[1]];
        words.extend(g.iter().map(|x| x.to_bits()));
        off
    }

    /// A texture placed in device space: pixel (x, y) of `tex` at device `(ox + x, oy + y)`.
    fn texture_spec(tex: &Rc<Texture>, ox: f64, oy: f64, alpha: f64, sampler: SamplerKind) -> PaintSpec {
        let (w, h) = (tex.width as f32, tex.height as f32);
        let rec = DrawRec {
            color: [0.0, 0.0, 0.0, alpha.clamp(0.0, 1.0) as f32],
            m0: [1.0 / w, 0.0, 0.0, 1.0 / h],
            m1: [-(ox as f32) / w, -(oy as f32) / h, 0.0, 0.0],
            k: [PaintKind::Image as u32, 0, 0, 0],
            ..DrawRec::default()
        };
        PaintSpec { rec, tex: Some(Sampled { tex: tex.clone(), sampler }) }
    }

    // MARK: drawing

    fn fill_blend(&mut self, mode: BlendMode) -> FillBlend {
        let b = match mode {
            BlendMode::Normal => FillBlend::Normal,
            BlendMode::Screen => FillBlend::Screen,
            BlendMode::PlusLighter => FillBlend::Plus,
            BlendMode::DestinationOut => FillBlend::DestOut,
            BlendMode::DestinationIn => FillBlend::DestIn,
            BlendMode::SourceAtop => FillBlend::SourceAtop,
            BlendMode::Multiply => FillBlend::Multiply,
            BlendMode::Copy => FillBlend::Copy,
            other => {
                self.res.warn_blend(&format!("{other:?}"));
                FillBlend::Normal
            }
        };
        if matches!(b, FillBlend::Multiply | FillBlend::Copy) && !self.res.dual_source {
            self.res.warn_blend(&format!("{b:?} (no dual-source blending on this GPU)"));
            return FillBlend::Normal;
        }
        b
    }

    fn clip_words(&mut self) -> (u32, u32) {
        let masks = self.state.clip.masks.clone();
        if masks.entries.is_empty() {
            return (0, 0);
        }
        let off = match masks.words.get() {
            Some(o) => o,
            None => {
                let o = self.rec.data.words.len() as u32;
                for e in &masks.entries {
                    self.rec.data.words.extend_from_slice(e);
                }
                masks.words.set(Some(o));
                o
            }
        };
        (off, masks.entries.len() as u32)
    }

    /// Adds the draw record and its quads, and the command that draws them into the current target.
    fn emit(&mut self, spec: PaintSpec, blend: FillBlend, rule: FillRule, grid: Option<Grid>, full: Option<IRect>, scissor: IRect) {
        let (clip_off, clip_n) = self.clip_words();
        let mut rec = spec.rec;
        rec.k[1] = (rule == FillRule::EvenOdd) as u32;
        rec.c = [clip_off, clip_n, rec.c[2], blend.shader_mode()];
        let draw = self.rec.data.draws.len() as u32;
        self.rec.data.draws.push(rec);
        let first = self.rec.data.insts.len() as u32;
        let all = blend == FillBlend::DestIn;
        if let Some(g) = grid {
            for i in 0..g.cols * g.rows {
                let c = self.rec.data.cells[(g.first + i) as usize];
                if all || c.seg_count > 0 || c.backdrop != NONE {
                    let (x, y) = g.cell_origin(i);
                    self.rec.data.insts.push(Inst { x, y, cell: g.first + i, draw });
                }
            }
        }
        if let Some(r) = full {
            let mut y = r.y0;
            while y < r.y1 {
                let mut x = r.x0;
                while x < r.x1 {
                    self.rec.data.insts.push(Inst { x, y, cell: NONE, draw });
                    x += CELL_W;
                }
                y += CELL_H;
            }
        }
        let count = self.rec.data.insts.len() as u32 - first;
        if count == 0 {
            return;
        }
        let t = self.target().clone();
        let s = scissor.intersect(&t.rect);
        let pass = self.rec.pass(&t.tex, t.origin());
        pass.cmds.push(Cmd::Fill { blend, tex: spec.tex, first, count, scissor: [s.x0, s.y0, s.x1, s.y1] });
    }

    /// Fills device-space polygons with `spec` under the current clip, alpha already in `spec`.
    fn fill_polys(&mut self, polys: &[Poly], rule: FillRule, spec: PaintSpec, blend: FillBlend) {
        let region = self.state.clip.rect.intersect(&self.target().rect);
        if region.is_empty() {
            return;
        }
        let all = blend == FillBlend::DestIn;
        let Some(grid) = prof::time(&prof::BIN, || cells::bin(polys, region, all, &mut self.rec.data)) else {
            return;
        };
        self.emit(spec, blend, rule, Some(grid), None, grid.area);
    }

    /// Covers `rect` (device pixels) fully with `spec`, under the current clip. A picture composited this
    /// way only touches its own rectangle, whatever the blend (as Core Graphics composites layers).
    fn fill_rect(&mut self, rect: IRect, spec: PaintSpec, blend: FillBlend) {
        let area = rect.intersect(&self.state.clip.rect).intersect(&self.target().rect);
        if area.is_empty() {
            return;
        }
        self.emit(spec, blend, FillRule::NonZero, None, Some(area), area);
    }

    /// Runs `draw`, giving whatever it draws the current shadow (as one picture) when one is set.
    fn shadowed(&mut self, bounds: IRect, draw: impl FnOnce(&mut GpuCanvas<'a>)) {
        match self.state.shadow {
            Some(s) if s.color.a > 0.0 => {
                let blend = self.state.blend;
                self.begin(1.0, blend, Some(bounds));
                draw(self);
                self.end_layer();
            }
            _ => draw(self),
        }
    }

    fn paint_polys(&mut self, polys: &[Poly], rule: FillRule, paint: &Paint) {
        let b = cells::bounds(polys).intersect(&self.state.clip.rect);
        if b.is_empty() && self.state.blend != BlendMode::DestinationIn {
            return;
        }
        if let Paint::Custom(c) = paint {
            match c.0.material() {
                None => {
                    self.custom_fallback(polys, rule, c.0.as_ref());
                    return;
                }
                Some(Material::Dream(d)) => {
                    self.dream(polys, rule, &d, b);
                    return;
                }
                Some(_) => {}
            }
        }
        self.shadowed(b, |c| {
            let ctm = c.state.ctm;
            let alpha = c.state.alpha;
            let Some(spec) = c.paint_spec(paint, &ctm, alpha) else { return };
            let blend = c.fill_blend(c.state.blend);
            c.fill_polys(polys, rule, spec, blend);
        });
    }

    /// A dream pressing: its shader runs over the shape's bounds into a scratch target of their size, then the
    /// shape is filled with that like a picture. The parameters go in the words, as `load()` in the shader
    /// reads them; positions become device pixels, and angles and y turn to the shader's y-up convention.
    fn dream(&mut self, polys: &[Poly], rule: FillRule, d: &overlay_draw::DreamMaterial, b: IRect) {
        if b.width() > 8192 || b.height() > 8192 {
            return;
        }
        let Some(src) = self.res.image(&d.record, self.rec) else { return };
        let Ok(t) = self.res.scratch(b.width() as u32, b.height() as u32) else { return };
        let ctm = self.state.ctm;
        let c = ctm.apply(pt(d.center[0] as f64, d.center[1] as f64));
        let scale = (ctm.a * ctm.d - ctm.b * ctm.c).abs().sqrt() as f32;
        let words = self.rec.data.words.len() as u32;
        let floats = [
            c.x as f32,
            c.y as f32,
            d.radius * scale,
            d.time,
            d.mix,
            -d.spin,
            -d.spin_velocity,
            d.hover,
            d.seed,
            d.tilt[0],
            d.tilt[1],
            d.pointer[0],
            d.pointer[1],
            d.accent[0],
            d.accent[1],
            d.accent[2],
        ];
        for v in floats {
            self.rec.data.word_f(v);
        }
        self.rec.data.words.push(d.transition);
        self.rec.data.word_f(d.light_dir[0]);
        self.rec.data.word_f(-d.light_dir[1]);
        self.rec.data.words.push(d.atlas as u32);
        let origin = (b.x0, b.y0);
        self.rec.clear(&t, origin);
        self.rec.pass(&t, origin).cmds.push(Cmd::Dream { style: d.style as u32, src, words });
        self.shadowed(b, |c| {
            let spec = GpuCanvas::texture_spec(&t, b.x0 as f64, b.y0 as f64, c.state.alpha, SamplerKind::Clamp);
            let blend = c.fill_blend(c.state.blend);
            c.fill_polys(polys, rule, spec, blend);
        });
    }

    /// A custom shader with no GPU program: shaded on the CPU over the shape's bounds, then drawn as a picture.
    fn custom_fallback(&mut self, polys: &[Poly], rule: FillRule, shader: &dyn overlay_draw::SpanShader) {
        let b = cells::bounds(polys).intersect(&self.state.clip.rect);
        if b.is_empty() || b.width() > 4096 || b.height() > 4096 {
            return;
        }
        let Some(inv) = self.state.ctm.invert() else { return };
        let (w, h) = (b.width() as usize, b.height() as usize);
        let mut px = vec![0u8; w * h * 4];
        let mut row = vec![[0.0f32; 4]; w];
        for y in 0..h {
            let (cx, cy) = (b.x0 as f64 + 0.5, (b.y0 + y as i32) as f64 + 0.5);
            let start = pt(inv.a * cx + inv.c * cy + inv.tx, inv.b * cx + inv.d * cy + inv.ty);
            shader.shade(start, (inv.a, inv.b), &mut row);
            for (x, c) in row.iter().enumerate() {
                let a = c[3].clamp(0.0, 1.0);
                let o = (y * w + x) * 4;
                px[o] = (c[0].clamp(0.0, a) * 255.0 + 0.5) as u8;
                px[o + 1] = (c[1].clamp(0.0, a) * 255.0 + 0.5) as u8;
                px[o + 2] = (c[2].clamp(0.0, a) * 255.0 + 0.5) as u8;
                px[o + 3] = (a * 255.0 + 0.5) as u8;
            }
        }
        let img = Image::from_premultiplied(w as u32, h as u32, px);
        let Some(tex) = self.res.image(&img, self.rec) else { return };
        let spec = GpuCanvas::texture_spec(&tex, b.x0 as f64, b.y0 as f64, self.state.alpha, SamplerKind::Clamp);
        let blend = self.fill_blend(self.state.blend);
        self.fill_polys(polys, rule, spec, blend);
    }

    // MARK: layers

    fn begin(&mut self, alpha: f64, blend: BlendMode, bounds: Option<IRect>) {
        let frame = Frame { depth: self.stack.len(), alpha: self.state.alpha * alpha.clamp(0.0, 1.0), blend, shadow: self.state.shadow };
        self.stack.push(self.state.clone());
        let mut rect = self.state.clip.rect.intersect(&self.target().rect);
        if let Some(b) = bounds {
            rect = rect.intersect(&b);
        }
        let tex = if rect.is_empty() { None } else { self.res.scratch(rect.width() as u32, rect.height() as u32).ok() };
        let rect = if tex.is_some() { rect } else { IRect::EMPTY };
        let tex = match tex {
            Some(t) => t,
            None => self.target().tex.clone(),
        };
        if !rect.is_empty() {
            self.rec.clear(&tex, (rect.x0, rect.y0));
        }
        self.targets.push(Target { tex, rect });
        self.state.alpha = 1.0;
        self.state.blend = BlendMode::Normal;
        self.state.shadow = None;
        // The clip's soft edges are applied once, when the layer is composited; inside it only its
        // rectangle limits drawing.
        self.state.clip = Clip::new(rect);
        self.frames.push(frame);
    }

    /// Composites `src` (a texture whose pixel (0, 0) sits at device `origin`, its content within `rect`)
    /// onto the current target, with a shadow first when there is one.
    fn composite(&mut self, src: &Rc<Texture>, origin: (f64, f64), rect: IRect, alpha: f64, blend: BlendMode, shadow: Option<Shadow>) {
        if rect.is_empty() {
            return;
        }
        let fb = self.fill_blend(blend);
        if let Some(sh) = shadow.filter(|s| s.color.a > 0.0) {
            let sigma = sh.blur / 2.0 * self.scale;
            let (ox, oy) = ((sh.offset.0 * self.scale).round() as i32, (sh.offset.1 * self.scale).round() as i32);
            let pad = (sigma * 3.0).ceil() as i32 + 1;
            let area = rect.offset(ox, oy).outset(pad).intersect(&self.state.clip.rect.outset(pad));
            if !area.is_empty() && area.width() <= 8192 && area.height() <= 8192 {
                if let Ok(a) = self.res.scratch(area.width() as u32, area.height() as u32) {
                    // The picture's coverage, moved by the offset, blurred, then painted in the shadow's colour.
                    self.rec.clear(&a, (area.x0, area.y0));
                    let spec = GpuCanvas::texture_spec(src, origin.0 + ox as f64, origin.1 + oy as f64, 1.0, SamplerKind::Clamp);
                    let moved = rect.offset(ox, oy).intersect(&area);
                    self.drawing_into(Target { tex: a.clone(), rect: area }, |c| c.fill_rect(moved, spec, FillBlend::Normal));
                    if let Some(blurred) = self.blur(&a, area, sigma) {
                        let mut spec = GpuCanvas::texture_spec(&blurred, area.x0 as f64, area.y0 as f64, 1.0, SamplerKind::Border);
                        spec.rec.k[0] = PaintKind::Mask as u32;
                        spec.rec.color = premul(sh.color, alpha);
                        self.fill_rect(area, spec, fb);
                    }
                }
            }
        }
        let spec = GpuCanvas::texture_spec(src, origin.0, origin.1, alpha, SamplerKind::Clamp);
        self.fill_rect(rect, spec, fb);
    }

    /// Runs `f` drawing into `t` alone: no clip masks, nothing outside it.
    fn drawing_into(&mut self, t: Target, f: impl FnOnce(&mut Self)) {
        let saved = std::mem::replace(&mut self.state.clip, Clip::new(t.rect));
        self.targets.push(t);
        f(self);
        self.targets.pop();
        self.state.clip = saved;
    }

    /// Blurs `a` (covering `area`) by `sigma` pixels in place, through a second scratch target.
    fn blur(&mut self, a: &Rc<Texture>, area: IRect, sigma: f64) -> Option<Rc<Texture>> {
        let b = self.res.scratch(area.width() as u32, area.height() as u32).ok()?;
        let words = self.gauss(sigma);
        let origin = (area.x0, area.y0);
        self.rec.clear(&b, origin);
        self.rec.pass(&b, origin).cmds.push(Cmd::Blur { src: a.clone(), words, dir: 0 });
        self.rec.clear(a, origin);
        self.rec.pass(a, origin).cmds.push(Cmd::Blur { src: b, words, dir: 1 });
        Some(a.clone())
    }

    /// A Gaussian's taps for `sigma`, paired so each sample sits between two texels: the count, then
    /// offset and weight per tap.
    fn gauss(&mut self, sigma: f64) -> u32 {
        let r = (sigma * 3.0).ceil().max(1.0) as i32;
        let w: Vec<f64> = (0..=r).map(|i| (-(i * i) as f64 / (2.0 * sigma * sigma)).exp()).collect();
        let total: f64 = w[0] + 2.0 * w[1..].iter().sum::<f64>();
        let mut taps = vec![(0.0f64, w[0] / total)];
        let mut i = 1;
        while i <= r as usize {
            let (a, b) = (w[i], if i < r as usize { w[i + 1] } else { 0.0 });
            let sum = a + b;
            let off = (i as f64 * a + (i + 1) as f64 * b) / sum.max(1e-12);
            taps.push((off, sum / total));
            taps.push((-off, sum / total));
            i += 2;
        }
        let off = self.rec.data.words.len() as u32;
        self.rec.data.words.push(taps.len() as u32);
        for (o, wt) in taps {
            self.rec.data.word_f(o as f32);
            self.rec.data.word_f(wt as f32);
        }
        off
    }

    fn device_rect(&self, r: Rect) -> IRect {
        device_rect(&self.state.ctm, r)
    }
}

fn device_rect(t: &Affine, r: Rect) -> IRect {
    let ps = [t.apply(pt(r.x, r.y)), t.apply(pt(r.x + r.width, r.y)), t.apply(pt(r.x, r.y + r.height)), t.apply(pt(r.x + r.width, r.y + r.height))];
    let (mut x0, mut y0, mut x1, mut y1) = (f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY);
    for p in ps {
        x0 = x0.min(p.x);
        y0 = y0.min(p.y);
        x1 = x1.max(p.x);
        y1 = y1.max(p.y);
    }
    if !(x0.is_finite() && y0.is_finite() && x1.is_finite() && y1.is_finite()) {
        return IRect::EMPTY;
    }
    IRect::covering(x0, y0, x1, y1)
}

/// The rectangle of whole pixels `polys` covers exactly, when they are one pixel-aligned rectangle.
fn pixel_rect(polys: &[Poly]) -> Option<IRect> {
    let [p] = polys else { return None };
    let mut pts: Vec<Point> = p.pts.clone();
    if pts.len() == 5 && pts[0] == pts[4] {
        pts.pop();
    }
    if pts.len() != 4 {
        return None;
    }
    let whole = |v: f64| (v - v.round()).abs() < 1e-3;
    if !pts.iter().all(|q| whole(q.x) && whole(q.y)) {
        return None;
    }
    for i in 0..4 {
        let (a, b) = (pts[i], pts[(i + 1) % 4]);
        if (a.x - b.x).abs() > 1e-3 && (a.y - b.y).abs() > 1e-3 {
            return None;
        }
    }
    let xs = pts.iter().map(|q| q.x.round() as i32);
    let ys = pts.iter().map(|q| q.y.round() as i32);
    Some(IRect::new(xs.clone().min()?, ys.clone().min()?, xs.max()?, ys.max()?))
}

fn key_of(parts: &[u64]) -> u64 {
    parts.iter().fold(0x9E37_79B9_7F4A_7C15u64, |h, v| mix(h, *v))
}

impl Canvas for GpuCanvas<'_> {
    fn save(&mut self) {
        self.stack.push(self.state.clone());
    }

    fn restore(&mut self) {
        // Never below an open layer's own save.
        let floor = self.frames.last().map_or(0, |f| f.depth + 1);
        if self.stack.len() > floor {
            self.state = self.stack.pop().unwrap();
        }
    }

    fn concat(&mut self, t: Affine) {
        let mut m = t.then(self.state.ctm);
        let snap = |v: f64| (v * 64.0).round() / 64.0;
        m.tx = snap(m.tx);
        m.ty = snap(m.ty);
        self.state.ctm = m;
    }

    fn clip(&mut self, path: &Path, rule: FillRule) {
        let old = self.state.clip.clone();
        let polys = prof::time(&prof::FLATTEN, || flatten(path, &self.state.ctm, TOLERANCE));
        // Rectangles on whole pixels just shrink the clip rectangle.
        if path.els.len() <= 6 {
            if let Some(r) = pixel_rect(&polys) {
                self.state.clip.rect = old.rect.intersect(&r);
                return;
            }
        }
        match prof::time(&prof::BIN, || cells::bin(&polys, old.rect, false, &mut self.rec.data)) {
            Some(g) => {
                let rect = g.area.intersect(&old.rect);
                let entry = [g.x0 as u32, g.y0 as u32, g.area.width() as u32, g.area.height() as u32, g.first, (rule == FillRule::EvenOdd) as u32];
                let print = path_print(path, &self.state.ctm, rule);
                self.state.clip = old.with(rect, entry, print);
            }
            None => self.state.clip = Clip::new(IRect::EMPTY),
        }
    }

    fn clip_out(&mut self, path: &Path, rule: FillRule) {
        let old = self.state.clip.clone();
        if old.rect.is_empty() {
            return;
        }
        let polys = prof::time(&prof::FLATTEN, || flatten(path, &self.state.ctm, TOLERANCE));
        if let Some(g) = prof::time(&prof::BIN, || cells::bin(&polys, old.rect, false, &mut self.rec.data)) {
            let entry = [g.x0 as u32, g.y0 as u32, g.area.width() as u32, g.area.height() as u32, g.first, (rule == FillRule::EvenOdd) as u32 | 2];
            let print = !path_print(path, &self.state.ctm, rule);
            self.state.clip = old.with(old.rect, entry, print);
        }
    }

    fn fill(&mut self, path: &Path, rule: FillRule, paint: &Paint) {
        self.note(1);
        self.note_state();
        self.note_path(path);
        self.note(rule as u64);
        self.note_paint(paint);
        let polys = prof::time(&prof::FLATTEN, || flatten(path, &self.state.ctm, TOLERANCE));
        self.paint_polys(&polys, rule, paint);
    }

    fn stroke(&mut self, path: &Path, style: &StrokeStyle, paint: &Paint) {
        self.note(2);
        self.note_state();
        self.note_path(path);
        self.note_f(style.width);
        self.note(style.cap as u64 * 7 + style.join as u64);
        if let Some((d, ph)) = &style.dash {
            for v in d {
                self.note_f(*v);
            }
            self.note_f(*ph);
        }
        self.note_paint(paint);
        let ctm = self.state.ctm;
        let tol = TOLERANCE / max_scale(&ctm).max(1e-9);
        let user = prof::time(&prof::FLATTEN, || flatten(path, &Affine::IDENTITY, tol));
        let mut outline = prof::time(&prof::FLATTEN, || stroke(&user, style, tol));
        for p in &mut outline {
            for q in &mut p.pts {
                *q = ctm.apply(*q);
            }
        }
        self.paint_polys(&outline, FillRule::NonZero, paint);
    }

    fn set_alpha(&mut self, alpha: f64) {
        self.state.alpha *= alpha.clamp(0.0, 1.0);
    }

    fn set_blend_mode(&mut self, mode: BlendMode) {
        self.state.blend = mode;
    }

    fn set_shadow(&mut self, shadow: Option<Shadow>) {
        self.state.shadow = shadow;
    }

    fn begin_layer(&mut self, alpha: f64, blend: BlendMode) {
        self.note(3);
        self.note_state();
        self.note_f(alpha);
        self.note(blend as u64);
        self.begin(alpha, blend, None);
    }

    fn begin_layer_in(&mut self, alpha: f64, blend: BlendMode, bounds: Rect) {
        self.note(4);
        self.note_state();
        self.note_f(alpha);
        self.note(blend as u64);
        let r = self.device_rect(bounds);
        self.begin(alpha, blend, Some(r));
    }

    fn end_layer(&mut self) {
        self.note(5);
        let Some(frame) = self.frames.pop() else { return };
        self.stack.truncate(frame.depth + 1);
        self.state = self.stack.pop().unwrap();
        let t = self.targets.pop().unwrap();
        if t.rect.is_empty() {
            return;
        }
        let o = (t.rect.x0 as f64, t.rect.y0 as f64);
        self.composite(&t.tex, o, t.rect, frame.alpha, frame.blend, frame.shadow);
    }

    fn cached(&mut self, key: u64, bounds: Rect, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        self.note(6);
        self.note_state();
        self.note(key);
        for v in [bounds.x, bounds.y, bounds.width, bounds.height] {
            self.note_f(v);
        }
        let ctm = self.state.ctm;
        // Kept per shape of the transform; where it lands (even between pixels) is the sampler's job.
        let whole = Affine { tx: 0.0, ty: 0.0, ..ctm };
        let k = key_of(&[key, whole.a.to_bits(), whole.b.to_bits(), whole.c.to_bits(), whole.d.to_bits(), bounds.x.to_bits(), bounds.y.to_bits(), bounds.width.to_bits(), bounds.height.to_bits(), self.scale.to_bits()]);
        let (alpha, blend, shadow) = (self.state.alpha, self.state.blend, self.state.shadow);
        let pic = match self.res.picture(k) {
            Some(p) => p,
            None => {
                let area = device_rect(&whole, bounds).outset(1);
                let tex = if area.is_empty() || area.width() > 4096 || area.height() > 4096 { None } else { self.res.target(area.width() as u32, area.height() as u32).ok() };
                let Some(tex) = tex else {
                    // Too big to keep: drawn as it would be composited, as one picture, but not kept.
                    let r = self.device_rect(bounds).outset(1);
                    self.begin(1.0, blend, Some(r));
                    draw(self);
                    self.end_layer();
                    return;
                };
                self.rec.clear(&tex, (area.x0, area.y0));
                self.stack.push(self.state.clone());
                self.frames.push(Frame { depth: self.stack.len() - 1, alpha: 1.0, blend: BlendMode::Normal, shadow: None });
                self.targets.push(Target { tex: tex.clone(), rect: area });
                self.state = State { ctm: whole, alpha: 1.0, blend: BlendMode::Normal, shadow: None, clip: Clip::new(area.outset(-1)) };
                draw(self);
                self.targets.pop();
                let f = self.frames.pop().unwrap();
                self.stack.truncate(f.depth + 1);
                self.state = self.stack.pop().unwrap();
                let p = Picture { tex, rect: area };
                self.res.keep_picture(k, p.clone());
                p
            }
        };
        let (tx, ty) = (ctm.tx, ctm.ty);
        let at = pic.rect.offset(tx.floor() as i32, ty.floor() as i32).outset(1);
        let origin = (pic.rect.x0 as f64 + tx, pic.rect.y0 as f64 + ty);
        self.composite(&pic.tex, origin, at, alpha, blend, shadow);
    }

    fn fill_blurred(&mut self, path: &Path, color: Color, radius: f64) {
        let t = self.state.ctm;
        let sigma = radius * (t.a * t.d - t.b * t.c).abs().sqrt();
        if sigma < 0.2 {
            self.fill(path, FillRule::NonZero, &Paint::Solid(color));
            return;
        }
        self.note(7);
        self.note_state();
        self.note_path(path);
        for v in [color.r, color.g, color.b, color.a, radius] {
            self.note_f(v);
        }
        if self.state.clip.rect.is_empty() {
            return;
        }
        // Blurred where it sits within a pixel to an eighth of one, then kept and moved by whole pixels.
        let (fx, fy) = (t.tx.floor(), t.ty.floor());
        let q = |f: f64| (f * 8.0).round() / 8.0;
        let local = Affine { tx: q(t.tx - fx), ty: q(t.ty - fy), ..t };
        let (ix, iy) = (fx as i32, fy as i32);
        let mut kh = 0xB10Bu64;
        for e in &path.els {
            let v = match *e {
                PathEl::MoveTo(a) | PathEl::LineTo(a) => [a.x, a.y, 0.0, 0.0, 0.0, 0.0],
                PathEl::QuadTo(a, b) => [a.x, a.y, b.x, b.y, 0.0, 1.0],
                PathEl::CubicTo(a, b, c) => [a.x, a.y, b.x, b.y, c.x, c.y],
                PathEl::Close => [0.5; 6],
            };
            for x in v {
                kh = mix(kh, x.to_bits());
            }
        }
        let key = key_of(&[kh, local.a.to_bits(), local.b.to_bits(), local.c.to_bits(), local.d.to_bits(), local.tx.to_bits(), local.ty.to_bits(), sigma.to_bits()]);
        let mask = match self.res.blur(key) {
            Some(p) => Some(p),
            None => {
                let pad = (sigma * 3.0).ceil() as i32 + 1;
                let polys = prof::time(&prof::FLATTEN, || flatten(path, &local, TOLERANCE));
                let area = cells::bounds(&polys).outset(pad);
                if area.is_empty() {
                    None
                } else if area.width() > 4096 || area.height() > 4096 {
                    // Too big to keep whole: only what can show is blurred, and not kept.
                    let vis = area.intersect(&self.state.clip.rect.offset(-ix, -iy).outset(pad));
                    if vis.is_empty() || vis.width() > 8192 || vis.height() > 8192 {
                        None
                    } else {
                        self.res.scratch(vis.width() as u32, vis.height() as u32).ok().and_then(|tex| {
                            self.rec.clear(&tex, (vis.x0, vis.y0));
                            let spec = PaintSpec { rec: DrawRec { color: [1.0; 4], ..DrawRec::default() }, tex: None };
                            self.drawing_into(Target { tex: tex.clone(), rect: vis }, |c| c.fill_polys(&polys, FillRule::NonZero, spec, FillBlend::Normal));
                            let blurred = self.blur(&tex, vis, sigma)?;
                            Some(Picture { tex: blurred, rect: vis })
                        })
                    }
                } else {
                    self.res.target(area.width() as u32, area.height() as u32).ok().and_then(|tex| {
                        self.rec.clear(&tex, (area.x0, area.y0));
                        let spec = PaintSpec { rec: DrawRec { color: [1.0; 4], ..DrawRec::default() }, tex: None };
                        self.drawing_into(Target { tex: tex.clone(), rect: area }, |c| c.fill_polys(&polys, FillRule::NonZero, spec, FillBlend::Normal));
                        let blurred = self.blur(&tex, area, sigma)?;
                        let p = Picture { tex: blurred, rect: area };
                        self.res.keep_blur(key, p.clone());
                        Some(p)
                    })
                }
            }
        };
        let Some(mask) = mask else { return };
        let area = mask.rect.offset(ix, iy);
        let mut spec = GpuCanvas::texture_spec(&mask.tex, area.x0 as f64, area.y0 as f64, 1.0, SamplerKind::Border);
        spec.rec.k[0] = PaintKind::Mask as u32;
        spec.rec.color = premul(color, self.state.alpha);
        let blend = self.fill_blend(self.state.blend);
        self.fill_rect(area, spec, blend);
    }

    fn draw_image(&mut self, image: &Image, dst: Rect) {
        if dst.width.abs() < 1e-9 || dst.height.abs() < 1e-9 {
            return;
        }
        self.note(8);
        self.note_state();
        self.note(image.id);
        for v in [dst.x, dst.y, dst.width, dst.height] {
            self.note_f(v);
        }
        let Some(tex) = self.res.image(image, self.rec) else { return };
        let ctm = self.state.ctm;
        let Some(inv) = ctm.invert() else { return };
        // Device pixels to the image's 0...1 square.
        let to_uv = inv.then(Affine::translate(-dst.x, -dst.y)).then(Affine::scale(1.0 / dst.width, 1.0 / dst.height));
        let polys = prof::time(&prof::FLATTEN, || flatten(&Path::rect(dst), &ctm, TOLERANCE));
        let b = cells::bounds(&polys).intersect(&self.state.clip.rect);
        if b.is_empty() {
            return;
        }
        self.shadowed(b, |c| {
            let rec = DrawRec {
                color: [0.0, 0.0, 0.0, c.state.alpha.clamp(0.0, 1.0) as f32],
                m0: [to_uv.a as f32, to_uv.b as f32, to_uv.c as f32, to_uv.d as f32],
                m1: [to_uv.tx as f32, to_uv.ty as f32, 0.0, 0.0],
                k: [PaintKind::Image as u32, 0, 0, 0],
                ..DrawRec::default()
            };
            let spec = PaintSpec { rec, tex: Some(Sampled { tex: tex.clone(), sampler: SamplerKind::Clamp }) };
            let blend = c.fill_blend(c.state.blend);
            c.fill_polys(&polys, FillRule::NonZero, spec, blend);
        });
    }

    fn measure_text(&mut self, text: &str, font: &Font) -> TextMetrics {
        crate::text::measure(text, font)
    }

    fn draw_text(&mut self, text: &str, font: &Font, origin: Point, color: Color) {
        if text.is_empty() || color.a <= 0.0 {
            return;
        }
        self.note(9);
        self.note_state();
        for b in text.bytes() {
            self.note(b as u64);
        }
        let family = match font.family {
            FontFamily::System => 1,
            FontFamily::Rounded => 2,
            FontFamily::Hand => 3,
        };
        for v in [font.size, origin.x, origin.y, color.r, color.g, color.b, color.a] {
            self.note_f(v);
        }
        self.note(family * 1000 + font.weight as u64 * 2 + font.monospaced_digits as u64);
        let run = crate::text::layout(text, font);
        if run.outline.is_empty() && run.bitmaps.is_empty() {
            return;
        }
        let at = Affine::translate(origin.x, origin.y).then(self.state.ctm);
        let polys = prof::time(&prof::FLATTEN, || flatten(&run.outline, &at, TOLERANCE));
        let mut bounds = cells::bounds(&polys);
        for (_, r) in &run.bitmaps {
            bounds = bounds.union(&self.device_rect(Rect::new(r.x + origin.x, r.y + origin.y, r.width, r.height)));
        }
        let bounds = bounds.intersect(&self.state.clip.rect);
        if bounds.is_empty() {
            return;
        }
        self.shadowed(bounds, |c| {
            let spec = PaintSpec { rec: DrawRec { color: premul(color, c.state.alpha), ..DrawRec::default() }, tex: None };
            let blend = c.fill_blend(c.state.blend);
            c.fill_polys(&polys, FillRule::NonZero, spec, blend);
            for (img, r) in &run.bitmaps {
                c.draw_image(img, Rect::new(r.x + origin.x, r.y + origin.y, r.width, r.height));
            }
        });
    }

    /// Drawn on the GPU in a submission of its own and read back: the caller wants pixels it can keep.
    /// That waits for the GPU, so it's for pictures made once and kept (the label's print, per track).
    fn snapshot(&mut self, width: f64, height: f64, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Option<Image> {
        let side = self.side.as_mut()?;
        let (w, h) = ((width * self.scale).ceil().clamp(1.0, 4096.0) as u32, (height * self.scale).ceil().clamp(1.0, 4096.0) as u32);
        let mut rec = Recording::default();
        let target = Texture::new(&self.res.gpu, w, h, crate::mem::Kind::Target, false).ok()?;
        let tables = std::mem::take(&mut self.res.tables);
        self.res.nested = true;
        {
            let rect = IRect::new(0, 0, w as i32, h as i32);
            let mut c = GpuCanvas::new(&mut rec, self.res, target.clone(), rect, self.scale, Affine::scale(self.scale, self.scale));
            draw(&mut c);
        }
        self.res.nested = false;
        self.res.tables = tables;
        let out = Texture::new(&self.res.gpu, w, h, crate::mem::Kind::Output, false).ok()?;
        rec.clear(&out, (0, 0));
        rec.pass(&out, (0, 0)).cmds.push(Cmd::Resolve { src: target, dither: false });
        let buf = Rc::new(crate::mem::Buffer::new(&self.res.gpu, w as u64 * h as u64 * 4, ash::vk::BufferUsageFlags::TRANSFER_DST).ok()?);
        rec.steps.push(crate::frame::Step::Readback(out, buf.clone()));
        if side.enc.is_none() {
            *side.enc = crate::frame::Encoder::new(&self.res.gpu).ok();
        }
        side.enc.as_mut()?.run(side.pipes, rec).ok()?;
        let mut px = vec![0u8; (w * h * 4) as usize];
        buf.read(0, &mut px);
        Some(Image::from_premultiplied(w, h, px))
    }

    fn pixel_scale(&self) -> f64 {
        self.scale
    }
}
