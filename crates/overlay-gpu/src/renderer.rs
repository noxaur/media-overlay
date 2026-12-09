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
//! Where the system composites layers itself (Core Animation on macOS), a `Batch` draws only their
//! contents instead: every layer that changed, in one submission that nobody waits for, each handed back
//! by `collect` as pixels at exactly the screen's density once the GPU is done, for the system to place
//! with its transform.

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

/// A layer's pixels as `Renderer::collect` (or `layers`) hands them back.
pub struct DrawnLayer {
    /// The layer as it was when these pixels were drawn: its bounds are what they cover.
    pub spec: LayerSpec,
    /// Its pixels (premultiplied RGBA, the bounds' size rounded up to whole points, at the scale) when they
    /// changed since the layer was last handed back; None when the system should keep what it shows.
    pub image: Option<Image>,
}

/// A layer drawn by a `Batch`: where it is drawn, its 8-bit copy, and where that is read back to.
struct Exported {
    target: Rc<Texture>,
    out: Rc<Texture>,
    buf: Rc<Buffer>,
    key: Option<u64>,
    print: u64,
    drawn_for: (f64, f64, f64),
    /// The batch it was last part of.
    seen: u64,
}

/// Where a layer's new pixels are read from, and their width and height.
type Readback = (Rc<Buffer>, u32, u32);

/// A kept layer is let go after this many batches without it (two seconds at 60 frames a second), so a
/// batch of only some layers (a panel redrawn between frames) doesn't throw away the others.
const UNSEEN_BATCHES: u64 = 120;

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
    /// Batches started, to tell when a kept layer was last asked for.
    batches: u64,
    /// The layers the submission in flight reads back, and what was drawn for each.
    pending: Vec<(LayerSpec, Readback)>,
    /// Pixels the GPU has finished that `collect` hasn't handed over yet.
    finished: Vec<DrawnLayer>,
    /// The frame in flight, and the finished picture of the last one, until `presented` hands it over.
    pending_frame: Option<PendingFrame>,
    presented: Option<Presented>,
    /// When the submission in flight was made (for `MO_FRAME_STATS`).
    submitted_at: Option<std::time::Instant>,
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
            batches: 0,
            pending: Vec::new(),
            finished: Vec::new(),
            pending_frame: None,
            presented: None,
            submitted_at: None,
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

    /// Draws a `size`-point scene at `scale` pixels per point and waits for it: `scene` hands its layers to
    /// the compositor (returning false when it couldn't draw). Returns the finished picture, or None when it
    /// is the same as last frame's (or there was no free output image to put it in).
    pub fn frame(&mut self, size: Size, scale: f64, output: &Output, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Result<Option<Presented>, String> {
        // Whatever is in flight shares the encoder and the caches: it is finished first (a batch's pixels
        // wait for `collect`; an earlier frame's picture is superseded by this one).
        self.complete(true)?;
        if !self.submit_frame(size, scale, output, scene)? {
            return Ok(None);
        }
        self.complete(true)?;
        Ok(self.presented.take())
    }

    /// Like `frame`, but doesn't wait: the frame is sent to the GPU and `presented` hands its picture over
    /// once it is done. True when a frame was sent; false when nothing changed, there was no free output
    /// image, or the GPU is still busy with the last one (whatever changed is drawn by the next call, so
    /// call this every frame).
    pub fn submit_frame(&mut self, size: Size, scale: f64, output: &Output, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Result<bool, String> {
        if !self.complete(false)? {
            return Ok(false);
        }
        let mut batch = self.batch();
        let sent = batch.frame(size, scale, output, scene)?;
        batch.submit()?;
        Ok(sent)
    }

    /// Records a frame of `scene` into `rec`, to be submitted with whatever else it holds: its layers, the
    /// composite and, for `Output::Pixels`, the read-back. None when nothing changed, there was no free output
    /// image, or `scene` couldn't draw (what it recorded is taken out of `rec` again).
    fn record_frame(
        &mut self,
        rec: &mut Recording,
        size: Size,
        scale: f64,
        output: &Output,
        scene: impl FnOnce(&mut dyn Compositor) -> bool,
    ) -> Result<Option<PendingFrame>, String> {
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
        let (mark, journal) = (rec.mark(), self.res.journal());
        let mut comp = GpuCompositor { r: self, rec, scale, quads: Vec::new(), print: 0xCBF2_9CE4_8422_2325 ^ (w as u64) << 32 ^ h as u64 };
        if !scene(&mut comp) {
            rec.rewind(mark);
            self.res.forget_since(journal);
            self.res.forget_tables_from(mark.words());
            return Ok(None);
        }
        let GpuCompositor { quads, print, .. } = comp;
        self.layers.retain(|_, l| l.seen);
        let changed = print != self.last_print;
        if !changed && rec.steps.len() == mark.steps() {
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
        self.last_print = print;
        if let Some(s) = self.stats.as_mut() {
            s.record_ms += t0.elapsed().as_secs_f64() * 1000.0;
        }
        Ok(Some(PendingFrame { out, readback, w, h }))
    }

    /// The picture of the last frame `submit_frame` (or a batch's `frame`) sent, once the GPU has finished it (waiting for it with
    /// `wait`). None while it is still being drawn, or when there is nothing new to show.
    pub fn presented(&mut self, wait: bool) -> Result<Option<Presented>, String> {
        self.complete(wait)?;
        Ok(self.presented.take())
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

    /// Starts a batch of kept layers, for a system that places them itself (see `Batch`). Whatever the GPU
    /// has finished meanwhile is collected first, without waiting.
    pub fn batch(&mut self) -> Batch<'_> {
        let failed = self.complete(false).err();
        self.batches += 1;
        let busy = self.enc.in_flight();
        Batch { r: self, rec: Recording::default(), scale: 1.0, visible: Vec::new(), reads: Vec::new(), scene: None, busy, failed, submitted: false }
    }

    /// Whether a batch is still on the GPU. While one is, a new batch draws nothing: its changed layers
    /// are drawn by the first batch after it finishes.
    pub fn busy(&self) -> bool {
        self.enc.in_flight()
    }

    /// The pixels of every layer the GPU finished drawing since the last call, oldest first: without
    /// `wait`, only what is already done; with it, after waiting for the batch in flight.
    pub fn collect(&mut self, wait: bool) -> Result<Vec<DrawnLayer>, String> {
        self.complete(wait)?;
        Ok(std::mem::take(&mut self.finished))
    }

    /// Finishes the submission in flight, if the GPU is done with it (or once it is, with `wait`): reads its
    /// layers back and lets the caches reuse what it held. True when nothing is in flight any more.
    fn complete(&mut self, wait: bool) -> Result<bool, String> {
        if !self.enc.in_flight() {
            return Ok(true);
        }
        match self.enc.finish(wait) {
            Ok(false) => Ok(false),
            Ok(true) => {
                if let Some(f) = self.pending_frame.take() {
                    self.presented = f.finish();
                }
                for (spec, (buf, w, h)) in self.pending.drain(..) {
                    let mut px = vec![0u8; (w * h * 4) as usize];
                    buf.read(0, &mut px);
                    self.finished.push(DrawnLayer { spec, image: Some(Image::from_premultiplied(w, h, px)) });
                }
                self.res.end_frame();
                if let (Some(at), Some(s)) = (self.submitted_at.take(), self.stats.as_mut()) {
                    s.gpu_ms += at.elapsed().as_secs_f64() * 1000.0;
                }
                Ok(true)
            }
            Err(e) => {
                // What it would have drawn is lost: every layer is drawn afresh.
                self.pending_frame = None;
                self.last_print = 0;
                self.pending.clear();
                self.exported.clear();
                Err(e)
            }
        }
    }

    /// Draws the contents of `scene`'s layers at `scale` pixels per point and waits for them: every visible
    /// layer in order, with pixels for those that changed (see `Batch`, which doesn't wait).
    pub fn layers(&mut self, scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Result<Vec<DrawnLayer>, String> {
        let mut done = self.collect(true)?;
        let mut batch = self.batch();
        batch.set_scale(scale);
        scene(&mut batch);
        let visible = batch.submit()?;
        done.extend(self.collect(true)?);
        let mut latest: HashMap<&'static str, Image> = HashMap::new();
        for d in done {
            if let Some(img) = d.image {
                latest.insert(d.spec.id, img);
            }
        }
        Ok(visible.into_iter().map(|spec| DrawnLayer { image: latest.remove(spec.id), spec }).collect())
    }

    /// Draws `draw` on a transparent `width × height` point canvas at `scale` and returns the pixels
    /// (for PNGs, tests and tools).
    pub fn render_image(&mut self, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Result<Image, String> {
        self.complete(true)?;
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

/// A frame on the GPU: the output image it finishes into, and where it is read back to (or None when it is
/// handed over as a DMA-BUF).
struct PendingFrame {
    out: SlotRef,
    readback: Option<Rc<Buffer>>,
    w: u32,
    h: u32,
}

impl PendingFrame {
    /// The finished picture, once the GPU is done with it.
    fn finish(self) -> Option<Presented> {
        let PendingFrame { out, readback, w, h } = self;
        match readback {
            Some(buf) => {
                let mut px = vec![0u8; (w * h * 4) as usize];
                buf.read(0, &mut px);
                Some(Presented::Pixels(Image::from_premultiplied(w, h, px)))
            }
            None => {
                #[cfg(target_os = "linux")]
                {
                    out.busy.store(true, Ordering::Release);
                    return crate::dmabuf::DmabufFrame::of(&out.tex, out.busy.clone()).map(Presented::Dmabuf);
                }
                #[allow(unreachable_code)]
                {
                    let _ = out;
                    None
                }
            }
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

/// One submission's worth of kept layers, for a system that composites them itself (Core Animation).
///
/// Layers are handed over as a `Compositor`'s are, at the batch's current scale (`set_scale` changes it
/// between layers, for views on screens of different density). A layer is drawn again only when its content
/// key changes or, without one, when it draws something different; `submit` sends all of them to the GPU
/// at once and returns without waiting, and `Renderer::collect` hands the pixels over once they are done.
/// While an earlier batch is still on the GPU nothing is drawn: the layers that changed are drawn by the
/// first batch after it.
pub struct Batch<'a> {
    r: &'a mut Renderer,
    rec: Recording,
    scale: f64,
    /// Every layer handed over, in order.
    visible: Vec<LayerSpec>,
    /// The layers drawn, and where their pixels will be read from.
    reads: Vec<(LayerSpec, Readback)>,
    /// A composited frame of a whole scene, sent with the layers (see `frame`).
    scene: Option<PendingFrame>,
    busy: bool,
    failed: Option<String>,
    submitted: bool,
}

impl Batch<'_> {
    /// Pixels per point for the layers handed over from now on.
    pub fn set_scale(&mut self, scale: f64) {
        self.scale = if scale.is_finite() && scale > 0.0 { scale } else { 1.0 };
    }

    /// Adds a frame of a whole scene, composited by the GPU with its layers' true transforms (as `submit_frame`
    /// sends one), to go with the batch's layers; `Renderer::presented` hands its picture over once done.
    /// False when it isn't sent: the GPU is busy, nothing changed, there is no free output image, or `scene`
    /// couldn't draw. At most one a batch.
    pub fn frame(&mut self, size: Size, scale: f64, output: &Output, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Result<bool, String> {
        if !self.drawing() || self.scene.is_some() {
            return Ok(false);
        }
        match self.r.record_frame(&mut self.rec, size, scale, output, scene) {
            Ok(f) => {
                let sent = f.is_some();
                self.scene = f;
                Ok(sent)
            }
            Err(e) => {
                self.failed = Some(e.clone());
                Err(e)
            }
        }
    }

    /// Whether this batch can draw (false while an earlier one is still on the GPU).
    pub fn drawing(&self) -> bool {
        !self.busy && self.failed.is_none()
    }

    /// Sends what was drawn to the GPU without waiting, and returns every layer handed over, in order.
    pub fn submit(mut self) -> Result<Vec<LayerSpec>, String> {
        self.submitted = true;
        let r = &mut *self.r;
        if let Some(e) = self.failed.take() {
            r.res.abandon();
            r.exported.clear();
            return Err(e);
        }
        let now = r.batches;
        r.exported.retain(|_, l| now - l.seen <= UNSEEN_BATCHES);
        let t0 = std::time::Instant::now();
        let shown = !self.reads.is_empty() || self.scene.is_some();
        if shown {
            let rec = std::mem::take(&mut self.rec);
            if let Err(e) = r.enc.submit(&r.pipes, rec) {
                r.exported.clear();
                r.last_print = 0;
                return Err(e);
            }
            r.pending = std::mem::take(&mut self.reads);
            r.pending_frame = self.scene.take();
            r.submitted_at = Some(std::time::Instant::now());
        } else if !self.busy {
            // Nothing to run (every recording was thrown away, or there was none): the caches move on.
            r.res.end_frame();
        }
        r.tick_stats(t0, shown, 0.0);
        Ok(std::mem::take(&mut self.visible))
    }

    fn draw(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) -> Result<Option<Readback>, String> {
        let (b, s) = (spec.bounds, self.scale);
        // As big as the bounds rounded up to whole points, as the system shows it (pixels 1:1).
        let (pw, ph) = (b.width.ceil().max(1.0), b.height.ceil().max(1.0));
        let (w, h) = (((pw * s).ceil() as u32).clamp(1, 8192), ((ph * s).ceil() as u32).clamp(1, 8192));
        let drawn_for = (b.width, b.height, s);
        let r = &mut *self.r;
        let now = r.batches;
        if let Some(l) = r.exported.get_mut(spec.id) {
            l.seen = now;
            if spec.content_key.is_some() && l.key == spec.content_key && l.drawn_for == drawn_for {
                return Ok(None);
            }
        }
        if self.busy {
            // Drawn by the first batch once the GPU is free: the layer's key and drawing are left as they
            // were, so that batch sees the change.
            return Ok(None);
        }
        let fits = r.exported.get(spec.id).is_some_and(|l| l.target.width == w && l.target.height == h);
        if !fits {
            let target = Texture::new(&r.gpu, w, h, Kind::Target, false)?;
            let out = Texture::new(&r.gpu, w, h, Kind::Output, false)?;
            let buf = Rc::new(Buffer::new(&r.gpu, w as u64 * h as u64 * 4, ash::vk::BufferUsageFlags::TRANSFER_DST)?);
            r.exported.insert(spec.id, Exported { target, out, buf, key: None, print: 0, drawn_for: (0.0, 0.0, 0.0), seen: now });
        }
        let l = &r.exported[spec.id];
        let (target, out, buf) = (l.target.clone(), l.out.clone(), l.buf.clone());
        let mark = self.rec.mark();
        let journal = r.res.journal();
        let t0 = std::time::Instant::now();
        let ctm = Affine::translate(-b.x, -b.y).then(Affine::scale(s, s));
        let print = {
            let side = crate::canvas::Side { pipes: &r.pipes, enc: &mut r.side };
            let mut c = GpuCanvas::new(&mut self.rec, &mut r.res, target.clone(), IRect::new(0, 0, w as i32, h as i32), s, ctm).with_side(side);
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

impl Compositor for Batch<'_> {
    fn layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        let b = spec.bounds;
        if spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        self.visible.push(spec.clone());
        if self.failed.is_some() {
            return;
        }
        match self.draw(spec, draw) {
            Ok(Some(read)) => self.reads.push((spec.clone(), read)),
            Ok(None) => {}
            Err(e) => self.failed = Some(format!("layer {}: {e}", spec.id)),
        }
    }
}

impl Drop for Batch<'_> {
    fn drop(&mut self) {
        // Dropped without being submitted: what it recorded never runs, so every layer is drawn afresh.
        if !self.submitted {
            self.r.res.abandon();
            self.r.exported.clear();
            self.r.last_print = 0;
        }
    }
}
