//! `Renderer`: the scene's layers drawn and kept as textures, composited with their true 4×4 transforms,
//! and resolved to an 8-bit picture once per frame.
//!
//! Each `LayerSpec` gets a texture that lives across frames. A layer is drawn again only when its content
//! key changes; a layer without a key is recorded every frame, and its recording is thrown away unrun when
//! it draws exactly what it drew last time (the canvas hashes every call). Layers that are kept are drawn
//! at a little more than the screen's density and given mips, so they stay crisp as they spin and tilt,
//! and smooth as they shrink. The transforms are applied by the GPU with perspective-correct sampling,
//! not approximated by a flat map. A frame that changes nothing produces no picture.
//!
//! Where the system composites layers itself (Core Animation on macOS), `layers` draws only their
//! contents instead: every layer that changed, in one submission, each handed back as pixels at exactly
//! the screen's density, for the system to place with its transform.

use std::collections::HashMap;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use overlay_core::geom::Size;
use overlay_draw::{Affine, Canvas, Compositor, Image, LayerSpec};
use crate::irect::IRect;

use crate::cache::Resources;
use crate::canvas::GpuCanvas;
use crate::device::Gpu;
use crate::frame::{Cmd, Encoder, Recording, Step};
use crate::mem::{Buffer, Kind, Texture};
use crate::pipes::{FillBlend, Pipes};

/// Where finished frames go.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Copied back to the CPU (works everywhere).
    Pixels,
    /// Left in GPU memory and exported as a DMA-BUF with one of these modifiers (Linux).
    #[cfg(target_os = "linux")]
    Dmabuf(Vec<u64>),
}

/// A finished frame.
pub enum Presented {
    /// Premultiplied RGBA, rows top to bottom.
    Pixels(Image),
    #[cfg(target_os = "linux")]
    Dmabuf(crate::dmabuf::DmabufFrame),
}

/// A kept layer.
struct Layer {
    tex: Rc<Texture>,
    key: Option<u64>,
    /// The hash of what was drawn.
    print: u64,
    /// Points wide and high, and pixels per point, the texture was drawn for.
    drawn_for: (f64, f64, f64),
    /// Counts redraws, so a frame knows when a texture's pixels changed.
    generation: u64,
    seen: bool,
}

/// A layer as `Renderer::layers` hands it back.
pub struct DrawnLayer {
    pub spec: LayerSpec,
    /// Its pixels (premultiplied RGBA, the bounds' size rounded up to whole points, at the scale) when they
    /// changed since the layer was last handed back; None when the system should keep what it shows.
    pub image: Option<Image>,
}

/// A layer drawn for `layers`: where it is drawn, its 8-bit copy, and where that is read back to.
struct Exported {
    target: Rc<Texture>,
    out: Rc<Texture>,
    buf: Rc<Buffer>,
    key: Option<u64>,
    print: u64,
    drawn_for: (f64, f64, f64),
    seen: bool,
}

/// An output image, and whether the consumer still holds it.
struct Slot {
    tex: Rc<Texture>,
    busy: Arc<AtomicBool>,
}

/// With `MO_FRAME_STATS` set: frames built and shown, layers drawn, and CPU time spent recording, every two seconds.
#[derive(Default)]
struct Stats {
    since: Option<std::time::Instant>,
    frames: u32,
    shown: u32,
    drawn: HashMap<&'static str, (u32, f64)>,
    record_ms: f64,
    gpu_ms: f64,
}

pub struct Renderer {
    pub(crate) gpu: Rc<Gpu>,
    pipes: Pipes,
    enc: Encoder,
    /// Runs snapshots (pictures a scene reads back) in submissions of their own.
    side: Option<Encoder>,
    res: Resources,
    layers: HashMap<&'static str, Layer>,
    exported: HashMap<&'static str, Exported>,
    accum: Option<Rc<Texture>>,
    slots: Vec<Slot>,
    slots_for: Option<(u32, u32, Output)>,
    /// Output images of an earlier size that the consumer still holds: kept (with their memory and file
    /// descriptor) until it lets go.
    retired: Vec<Slot>,
    /// Where frames read back to the CPU land.
    readback: Option<Rc<Buffer>>,
    last_print: u64,
    stats: Option<Stats>,
}

fn mix(h: u64, v: u64) -> u64 {
    (h ^ v).wrapping_mul(0x0100_0000_01B3).rotate_left(5)
}

/// Kept layers are drawn this much denser than the screen, so turning and tilting them resamples detail
/// the screen can show rather than blurring it.
const SUPERSAMPLE: f64 = 1.5;
/// Layer textures are made in steps of this many pixels.
const LAYER_STEP: u32 = 16;
/// ...unless that would make them bigger than this many pixels a side.
const SUPERSAMPLE_LIMIT: f64 = 2048.0;

impl Renderer {
    pub fn new() -> Result<Renderer, String> {
        let gpu = Rc::new(Gpu::new()?);
        let pipes = Pipes::new(&gpu)?;
        let enc = Encoder::new(&gpu)?;
        let res = Resources::new(&gpu, pipes.has(FillBlend::Multiply));
        Ok(Renderer {
            gpu,
            pipes,
            enc,
            side: None,
            res,
            layers: HashMap::new(),
            exported: HashMap::new(),
            accum: None,
            slots: Vec::new(),
            slots_for: None,
            retired: Vec::new(),
            readback: None,
            last_print: 0,
            stats: std::env::var_os("MO_FRAME_STATS").map(|_| Stats::default()),
        })
    }

    pub fn device_name(&self) -> &str {
        &self.gpu.name
    }

    /// The DMA-BUF modifiers this GPU can render frames into.
    #[cfg(target_os = "linux")]
    pub fn dmabuf_modifiers(&self) -> Vec<u64> {
        if self.gpu.dmabuf.is_none() {
            return Vec::new();
        }
        crate::dmabuf::modifiers(&self.gpu)
    }

    /// Draws a `size`-point scene at `scale` pixels per point: `scene` hands its layers to the compositor
    /// (returning false when it couldn't draw). Returns the finished picture, or None when it is the same
    /// as last frame's (or there was no free output image to put it in).
    pub fn frame(&mut self, size: Size, scale: f64, output: &Output, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Result<Option<Presented>, String> {
        let t0 = std::time::Instant::now();
        let mut scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        // Images go up to 8192 pixels a side: a bigger frame is drawn less densely instead.
        scale = scale.min(8192.0 / size.width.max(size.height).max(1.0));
        let (w, h) = ((size.width * scale).ceil().clamp(1.0, 8192.0) as u32, (size.height * scale).ceil().clamp(1.0, 8192.0) as u32);
        // An image to finish into first: recording layers and then not running them would leave their
        // kept textures out of step with what the cache says they hold.
        let Some(out) = self.slot(w, h, output)? else {
            // Every output image is still being shown: try again next frame.
            self.last_print = 0;
            return Ok(None);
        };
        for l in self.layers.values_mut() {
            l.seen = false;
        }
        let mut rec = Recording::default();
        let mut comp = GpuCompositor { r: self, rec: &mut rec, scale, quads: Vec::new(), print: 0xCBF2_9CE4_8422_2325 ^ (w as u64) << 32 ^ h as u64 };
        if !scene(&mut comp) {
            self.res.abandon();
            return Ok(None);
        }
        let GpuCompositor { quads, print, .. } = comp;
        self.layers.retain(|_, l| l.seen);
        let changed = print != self.last_print;
        if !changed && rec.steps.is_empty() {
            self.res.end_frame();
            self.tick_stats(t0, false, 0.0);
            return Ok(None);
        }
        let accum = match &self.accum {
            Some(a) if a.width == w && a.height == h => a.clone(),
            _ => {
                let a = Texture::new(&self.gpu, w, h, Kind::Target, false)?;
                self.accum = Some(a.clone());
                a
            }
        };
        rec.clear(&accum, (0, 0));
        for (tex, words) in quads {
            rec.pass(&accum, (0, 0)).cmds.push(Cmd::Composite { tex, words });
        }
        rec.clear(&out.tex, (0, 0));
        rec.pass(&out.tex, (0, 0)).cmds.push(Cmd::Resolve { src: accum, dither: true });
        let readback = match output {
            Output::Pixels => {
                let need = w as u64 * h as u64 * 4;
                let buf = match &self.readback {
                    Some(b) if b.size >= need => b.clone(),
                    _ => {
                        let b = Rc::new(Buffer::new(&self.gpu, need, ash::vk::BufferUsageFlags::TRANSFER_DST)?);
                        self.readback = Some(b.clone());
                        b
                    }
                };
                rec.steps.push(Step::Readback(out.tex.clone(), buf.clone()));
                Some(buf)
            }
            #[cfg(target_os = "linux")]
            Output::Dmabuf(_) => {
                rec.steps.push(Step::Release(out.tex.clone()));
                None
            }
        };
        let recorded = t0.elapsed().as_secs_f64() * 1000.0;
        let t1 = std::time::Instant::now();
        self.enc.run(&self.pipes, rec)?;
        let gpu_ms = t1.elapsed().as_secs_f64() * 1000.0;
        self.res.end_frame();
        self.last_print = print;
        self.tick_stats(t0, true, gpu_ms);
        if let Some(s) = self.stats.as_mut() {
            s.record_ms += recorded;
        }
        match readback {
            Some(buf) => {
                let mut px = vec![0u8; (w * h * 4) as usize];
                buf.read(0, &mut px);
                Ok(Some(Presented::Pixels(Image::from_premultiplied(w, h, px))))
            }
            None => {
                #[cfg(target_os = "linux")]
                {
                    out.busy.store(true, Ordering::Release);
                    return Ok(crate::dmabuf::DmabufFrame::of(&out.tex, out.busy.clone()).map(Presented::Dmabuf));
                }
                #[allow(unreachable_code)]
                Ok(None)
            }
        }
    }

    /// A free output image for a `w × h` frame.
    fn slot(&mut self, w: u32, h: u32, output: &Output) -> Result<Option<SlotRef>, String> {
        let want = Some((w, h, output.clone()));
        self.retired.retain(|s| s.busy.load(Ordering::Acquire));
        if self.slots_for != want {
            self.retired.extend(self.slots.drain(..).filter(|s| s.busy.load(Ordering::Acquire)));
            self.slots_for = want;
            // A new kind of output shows the next frame whatever it is.
            self.last_print = 0;
        }
        if let Some(s) = self.slots.iter().find(|s| !s.busy.load(Ordering::Acquire)) {
            return Ok(Some(SlotRef { tex: s.tex.clone(), busy: s.busy.clone() }));
        }
        if self.slots.len() >= 6 {
            return Ok(None);
        }
        let tex = match output {
            Output::Pixels => Texture::new(&self.gpu, w, h, Kind::Output, false)?,
            #[cfg(target_os = "linux")]
            Output::Dmabuf(mods) => crate::dmabuf::exportable(&self.gpu, w, h, mods).map_err(|e| format!("DMA-BUF export: {e}"))?,
        };
        let busy = Arc::new(AtomicBool::new(false));
        self.slots.push(Slot { tex: tex.clone(), busy: busy.clone() });
        Ok(Some(SlotRef { tex, busy }))
    }

    /// Draws the contents of `scene`'s layers at `scale` pixels per point, for a system that places them
    /// itself: every visible layer in order, with pixels for those that changed. A layer is drawn again only
    /// when its content key changes (or, without one, when it draws something different), and all of them
    /// in one submission. Each texture, and the memory it is read back through, is kept for the next frame.
    pub fn layers(&mut self, scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Result<Vec<DrawnLayer>, String> {
        let t0 = std::time::Instant::now();
        let scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
        for l in self.exported.values_mut() {
            l.seen = false;
        }
        let mut rec = Recording::default();
        let mut comp = ExportCompositor { r: self, rec: &mut rec, scale, drawn: Vec::new(), failed: None };
        scene(&mut comp);
        let ExportCompositor { drawn, failed, .. } = comp;
        if let Some(e) = failed {
            self.res.abandon();
            // What was half recorded is gone: every layer is drawn afresh next time.
            self.exported.clear();
            return Err(e);
        }
        self.exported.retain(|_, l| l.seen);
        let changed = drawn.iter().filter(|(_, d)| d.is_some()).count();
        let mut gpu_ms = 0.0;
        if changed > 0 {
            let t1 = std::time::Instant::now();
            if let Err(e) = self.enc.run(&self.pipes, rec) {
                self.exported.clear();
                return Err(e);
            }
            gpu_ms = t1.elapsed().as_secs_f64() * 1000.0;
        }
        self.res.end_frame();
        self.tick_stats(t0, changed > 0, gpu_ms);
        Ok(drawn
            .into_iter()
            .map(|(spec, read)| {
                let image = read.map(|(buf, w, h)| {
                    let mut px = vec![0u8; (w * h * 4) as usize];
                    buf.read(0, &mut px);
                    Image::from_premultiplied(w, h, px)
                });
                DrawnLayer { spec, image }
            })
            .collect())
    }

    /// Draws `draw` on a transparent `width × height` point canvas at `scale` and returns the pixels
    /// (for PNGs, tests and tools).
    pub fn render_image(&mut self, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Result<Image, String> {
        let scale = scale.min(8192.0 / width.max(height).max(1.0));
        let (w, h) = ((width * scale).ceil().clamp(1.0, 8192.0) as u32, (height * scale).ceil().clamp(1.0, 8192.0) as u32);
        let mut rec = Recording::default();
        let target = Texture::new(&self.gpu, w, h, Kind::Target, false)?;
        {
            let rect = IRect::new(0, 0, w as i32, h as i32);
            let side = crate::canvas::Side { pipes: &self.pipes, enc: &mut self.side };
            let mut c = GpuCanvas::new(&mut rec, &mut self.res, target.clone(), rect, scale, Affine::scale(scale, scale)).with_side(side);
            draw(&mut c);
        }
        let out = Texture::new(&self.gpu, w, h, Kind::Output, false)?;
        rec.clear(&out, (0, 0));
        rec.pass(&out, (0, 0)).cmds.push(Cmd::Resolve { src: target, dither: false });
        let buf = Rc::new(Buffer::new(&self.gpu, w as u64 * h as u64 * 4, ash::vk::BufferUsageFlags::TRANSFER_DST)?);
        rec.steps.push(Step::Readback(out, buf.clone()));
        self.enc.run(&self.pipes, rec)?;
        self.res.end_frame();
        let mut px = vec![0u8; (w * h * 4) as usize];
        buf.read(0, &mut px);
        Ok(Image::from_premultiplied(w, h, px))
    }

    fn tick_stats(&mut self, t0: std::time::Instant, shown: bool, gpu_ms: f64) {
        let Some(s) = self.stats.as_mut() else { return };
        let start = *s.since.get_or_insert(t0);
        s.frames += 1;
        s.shown += shown as u32;
        s.gpu_ms += gpu_ms;
        let span = start.elapsed().as_secs_f64();
        if span >= 2.0 {
            let mut line = format!(
                "gpu frames {:.0}/s, shown {:.0}/s, record {:.2} ms, submit+wait {:.2} ms",
                s.frames as f64 / span,
                s.shown as f64 / span,
                s.record_ms / s.frames.max(1) as f64,
                s.gpu_ms / s.shown.max(1) as f64
            );
            let (fl, bin) = crate::canvas::prof::take();
            let made = crate::mem::CREATED.with(|c| c.replace(0));
            line += &format!(
                " (flatten+stroke {:.2} ms, cells {:.2} ms, {:.1} images made)",
                fl / s.frames.max(1) as f64,
                bin / s.frames.max(1) as f64,
                made as f64 / s.frames.max(1) as f64
            );
            let mut drawn: Vec<_> = s.drawn.iter().collect();
            drawn.sort_by_key(|(id, _)| **id);
            for (id, (n, ms)) in drawn {
                line += &format!("  {id}: {:.0}/s {:.2} ms", *n as f64 / span, ms / (*n).max(1) as f64);
            }
            eprintln!("{line}");
            *s = Stats { since: Some(std::time::Instant::now()), ..Stats::default() };
        }
    }
}

struct SlotRef {
    tex: Rc<Texture>,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    busy: Arc<AtomicBool>,
}

/// Receives one frame's layers.
struct GpuCompositor<'a> {
    r: &'a mut Renderer,
    rec: &'a mut Recording,
    scale: f64,
    /// Each visible layer's texture and the words holding its placement, back to front.
    quads: Vec<(Rc<Texture>, u32)>,
    print: u64,
}

impl Compositor for GpuCompositor<'_> {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let b = spec.bounds;
        if spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        let mut s = self.scale;
        if spec.content_key.is_some() && b.width.max(b.height) * s * SUPERSAMPLE <= SUPERSAMPLE_LIMIT {
            s *= SUPERSAMPLE;
        }
        // One transparent pixel round the content, so the quad's edges fade when it is tilted.
        let (tw, th) = ((b.width * s).ceil() as u32 + 2, (b.height * s).ceil() as u32 + 2);
        let drawn_for = (b.width, b.height, s);
        let r = &mut *self.r;
        let old = r.layers.get(spec.id);
        let reuse = spec.content_key.is_some() && old.is_some_and(|l| l.key == spec.content_key && l.drawn_for == drawn_for);
        if !reuse {
            // A layer that grows or shrinks by a pixel as it moves keeps its texture: sizes go up in steps.
            let fits = |t: &Texture| t.width >= tw && t.height >= th && t.width <= tw + 2 * LAYER_STEP && t.height <= th + 2 * LAYER_STEP;
            let tex = match old {
                Some(l) if fits(&l.tex) => l.tex.clone(),
                _ => match Texture::new(&r.gpu, tw.next_multiple_of(LAYER_STEP), th.next_multiple_of(LAYER_STEP), Kind::Target, true) {
                    Ok(t) => t,
                    Err(e) => {
                        eprintln!("overlay-gpu: layer {}: {e}", spec.id);
                        return;
                    }
                },
            };
            let mark = self.rec.mark();
            let journal = r.res.journal();
            let t0 = std::time::Instant::now();
            let ctm = Affine::translate(-b.x, -b.y).then(Affine::scale(s, s)).then(Affine::translate(1.0, 1.0));
            let print = {
                let rect = IRect::new(0, 0, tw as i32, th as i32);
                let side = crate::canvas::Side { pipes: &r.pipes, enc: &mut r.side };
                let mut c = GpuCanvas::new(self.rec, &mut r.res, tex.clone(), rect, s, ctm).with_side(side);
                c.limit(IRect::new(1, 1, tw as i32 - 1, th as i32 - 1));
                draw(&mut c);
                c.print()
            };
            let same = spec.content_key.is_none() && old.is_some_and(|l| l.print == print && l.drawn_for == drawn_for && Rc::ptr_eq(&l.tex, &tex));
            if same {
                self.rec.rewind(mark);
                r.res.forget_since(journal);
                r.res.forget_tables_from(mark.words());
            } else {
                self.rec.steps.push(Step::Mips(tex.clone()));
                let generation = old.map_or(0, |l| l.generation + 1);
                r.layers.insert(spec.id, Layer { tex, key: spec.content_key, print, drawn_for, generation, seen: true });
                if let Some(st) = r.stats.as_mut() {
                    let e = st.drawn.entry(spec.id).or_default();
                    e.0 += 1;
                    e.1 += t0.elapsed().as_secs_f64() * 1000.0;
                }
            }
        }
        let l = r.layers.get_mut(spec.id).unwrap();
        l.seen = true;
        let tex = l.tex.clone();
        // The quad in scene points: the content's box, and the border pixel on every side.
        let px = 1.0 / s;
        let quad = [b.x - px, b.y - px, b.x + (tex.width as f64 - 1.0) * px, b.y + (tex.height as f64 - 1.0) * px];
        let words = self.rec.data.words.len() as u32;
        for row in &spec.transform.m {
            for v in row {
                self.rec.data.word_f(*v as f32);
            }
        }
        for v in quad {
            self.rec.data.word_f(v as f32);
        }
        self.rec.data.word_f(spec.opacity as f32);
        self.rec.data.word_f(self.scale as f32);
        let mut h = mix(self.print, l.generation);
        h = mix(h, Rc::as_ptr(&tex) as u64);
        for v in spec.transform.m.iter().flatten().chain(&[spec.opacity, b.x, b.y, b.width, b.height]) {
            h = mix(h, v.to_bits());
        }
        self.print = h;
        self.quads.push((tex, words));
    }
}

/// Where a layer's new pixels are read from, and their width and height.
type Readback = (Rc<Buffer>, u32, u32);

/// Receives one frame's layers for `Renderer::layers`.
struct ExportCompositor<'a> {
    r: &'a mut Renderer,
    rec: &'a mut Recording,
    scale: f64,
    /// Each visible layer, back to front, with where its new pixels will be read from (and their size).
    drawn: Vec<(LayerSpec, Option<Readback>)>,
    failed: Option<String>,
}

impl ExportCompositor<'_> {
    fn draw(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Result<Option<Readback>, String> {
        let (b, s) = (spec.bounds, self.scale);
        // As big as the bounds rounded up to whole points, as the system shows it (pixels 1:1).
        let (pw, ph) = (b.width.ceil().max(1.0), b.height.ceil().max(1.0));
        let (w, h) = (((pw * s).ceil() as u32).clamp(1, 8192), ((ph * s).ceil() as u32).clamp(1, 8192));
        let drawn_for = (b.width, b.height, s);
        let r = &mut *self.r;
        let old = r.exported.get_mut(spec.id);
        if let Some(l) = old.as_ref() {
            if spec.content_key.is_some() && l.key == spec.content_key && l.drawn_for == drawn_for {
                r.exported.get_mut(spec.id).unwrap().seen = true;
                return Ok(None);
            }
        }
        let fits = old.as_ref().is_some_and(|l| l.target.width == w && l.target.height == h);
        if !fits {
            let target = Texture::new(&r.gpu, w, h, Kind::Target, false)?;
            let out = Texture::new(&r.gpu, w, h, Kind::Output, false)?;
            let buf = Rc::new(Buffer::new(&r.gpu, w as u64 * h as u64 * 4, ash::vk::BufferUsageFlags::TRANSFER_DST)?);
            r.exported.insert(spec.id, Exported { target, out, buf, key: None, print: 0, drawn_for: (0.0, 0.0, 0.0), seen: true });
        }
        let l = r.exported.get_mut(spec.id).unwrap();
        l.seen = true;
        let (target, out, buf) = (l.target.clone(), l.out.clone(), l.buf.clone());
        let mark = self.rec.mark();
        let journal = r.res.journal();
        let t0 = std::time::Instant::now();
        let ctm = Affine::translate(-b.x, -b.y).then(Affine::scale(s, s));
        let print = {
            let side = crate::canvas::Side { pipes: &r.pipes, enc: &mut r.side };
            let mut c = GpuCanvas::new(self.rec, &mut r.res, target.clone(), IRect::new(0, 0, w as i32, h as i32), s, ctm).with_side(side);
            draw(&mut c);
            c.print()
        };
        let l = r.exported.get_mut(spec.id).unwrap();
        if spec.content_key.is_none() && fits && l.print == print && l.drawn_for == drawn_for {
            // The same drawing as last time: nothing to run or hand over.
            self.rec.rewind(mark);
            r.res.forget_since(journal);
            r.res.forget_tables_from(mark.words());
            return Ok(None);
        }
        (l.key, l.print, l.drawn_for) = (spec.content_key, print, drawn_for);
        self.rec.clear(&out, (0, 0));
        self.rec.pass(&out, (0, 0)).cmds.push(Cmd::Resolve { src: target, dither: true });
        self.rec.steps.push(Step::Readback(out, buf.clone()));
        if let Some(st) = r.stats.as_mut() {
            let e = st.drawn.entry(spec.id).or_default();
            e.0 += 1;
            e.1 += t0.elapsed().as_secs_f64() * 1000.0;
        }
        Ok(Some((buf, w, h)))
    }
}

impl Compositor for ExportCompositor<'_> {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let b = spec.bounds;
        if self.failed.is_some() || spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        match self.draw(spec, draw) {
            Ok(read) => self.drawn.push((spec.clone(), read)),
            Err(e) => self.failed = Some(format!("layer {}: {e}", spec.id)),
        }
    }
}
