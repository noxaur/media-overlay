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

use overlay_core::geom::{Point, Size};
use overlay_draw::compose::MeshCompositor;
use overlay_draw::{Affine, Canvas, Compositor, Image, LayerSpec};
use crate::irect::IRect;

use crate::cache::Resources;
use crate::canvas::{mix, GpuCanvas};
use crate::device::Gpu;
use crate::frame::{Cmd, Encoder, Recording, Step};
use crate::mem::{Buffer, Kind, Texture};
use crate::mesh::Mesh;
use crate::pipes::Pipes;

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

/// A layer's pixels as `Renderer::collect` hands them back.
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
#[derive(Clone)]
struct Slot {
    tex: Rc<Texture>,
    busy: Arc<AtomicBool>,
}

/// With `MO_FRAME_STATS` set: frames built and shown, what each layer costs to draw, and the time spent
/// recording and waiting for the GPU, every two seconds.
#[derive(Default)]
struct Stats {
    since: Option<std::time::Instant>,
    frames: u32,
    shown: u32,
    drawn: HashMap<&'static str, (u32, f64)>,
    record_ms: f64,
    gpu_ms: f64,
}

impl Stats {
    /// A layer was drawn, since `t0`.
    fn layer(&mut self, id: &'static str, t0: std::time::Instant) {
        let e = self.drawn.entry(id).or_default();
        e.0 += 1;
        e.1 += t0.elapsed().as_secs_f64() * 1000.0;
    }
}

/// The scale a `width × height` point picture is drawn at (images go up to 8192 pixels a side, so a bigger
/// one is drawn less densely), and its size in pixels.
fn pixels(width: f64, height: f64, scale: f64) -> (f64, u32, u32) {
    let scale = scale.min(8192.0 / width.max(height).max(1.0));
    (scale, (width * scale).ceil().clamp(1.0, 8192.0) as u32, (height * scale).ceil().clamp(1.0, 8192.0) as u32)
}

pub struct Renderer {
    pub(crate) perf: Option<crate::perf::Run>,
    pub(crate) gpu: Rc<Gpu>,
    enc: Encoder,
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
    depth: Option<Rc<Texture>>,
    multisample: Option<Rc<Texture>>,
    meshes: HashMap<(usize, usize), Rc<Mesh>>,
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
        let pipes = Rc::new(Pipes::new(&gpu)?);
        let enc = Encoder::new(&gpu, &pipes)?;
        let res = Resources::new(&gpu, &pipes);
        Ok(Renderer {
            perf: None,
            gpu,
            enc,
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
            depth: None,
            multisample: None,
            meshes: HashMap::new(),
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
        let (scale, w, h) = pixels(size.width, size.height, if scale.is_finite() && scale > 0.0 { scale } else { 1.0 });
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
        let mut comp = GpuCompositor { r: self, rec, scale, placements: Vec::new(), print: 0xCBF2_9CE4_8422_2325 ^ (w as u64) << 32 ^ h as u64 };
        if !scene(&mut comp) {
            self.res.rewind(rec, mark, journal);
            self.layers.clear();
            self.last_print = 0;
            return Ok(None);
        }
        let GpuCompositor { placements, print, .. } = comp;
        self.layers.retain(|_, l| l.seen);
        let changed = print != self.last_print;
        if !changed && rec.steps.len() == mark.steps {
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
        let pass = rec.pass(&accum, (0, 0));
        if placements.iter().any(|p| p.geometry.is_some()) {
            if self.depth.as_ref().is_none_or(|t| (t.width, t.height) != (w, h)) {
                if self.gpu.mesh_samples != ash::vk::SampleCountFlags::TYPE_1 {
                    self.multisample = Some(Texture::new(&self.gpu, w, h, Kind::Multisample, false)?);
                }
                self.depth = Some(Texture::new(&self.gpu, w, h, Kind::Depth, false)?);
            }
            pass.depth = self.depth.clone();
            pass.multisample = self.multisample.clone();
        }
        for Placement { tex, words, geometry, translucent } in placements {
            let mesh = if let Some(data) = geometry {
                let id = (data.as_ptr() as usize, data.len());
                if let std::collections::hash_map::Entry::Vacant(entry) = self.meshes.entry(id) {
                    entry.insert(Rc::new(Mesh::upload(&self.gpu, data)?));
                }
                Some(self.meshes[&id].clone())
            } else {
                None
            };
            pass.cmds.push(Cmd::Composite { tex, words, mesh, translucent });
        }
        rec.resolve(accum, &out.tex, true);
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

    // Layer keys are updated while recording, before their textures are painted.
    fn abandon_recording(&mut self) {
        self.res.abandon();
        self.exported.clear();
        self.layers.clear();
        self.last_print = 0;
    }

    /// Makes the next frame come back as a picture even when it draws exactly what the last one did: for a
    /// consumer that let go of the last picture (a window that was hidden and cleared).
    pub fn show_next_frame(&mut self) {
        self.last_print = 0;
    }

    /// The picture of the last frame `submit_frame` (or a batch's `frame`) sent, once the GPU has finished it (waiting for it with
    /// `wait`). None while it is still being drawn, or when there is nothing new to show.
    pub fn presented(&mut self, wait: bool) -> Result<Option<Presented>, String> {
        self.complete(wait)?;
        Ok(self.presented.take())
    }

    /// A free output image for a `w × h` frame.
    fn slot(&mut self, w: u32, h: u32, output: &Output) -> Result<Option<Slot>, String> {
        let want = Some((w, h, output.clone()));
        self.retired.retain(|s| s.busy.load(Ordering::Acquire));
        if self.slots_for != want {
            self.retired.extend(self.slots.drain(..).filter(|s| s.busy.load(Ordering::Acquire)));
            self.slots_for = want;
            // A new kind of output shows the next frame whatever it is.
            self.last_print = 0;
        }
        if let Some(s) = self.slots.iter().find(|s| !s.busy.load(Ordering::Acquire)) {
            return Ok(Some(s.clone()));
        }
        if self.slots.len() >= 6 {
            return Ok(None);
        }
        let tex = match output {
            Output::Pixels => Texture::new(&self.gpu, w, h, Kind::Output, false)?,
            #[cfg(target_os = "linux")]
            Output::Dmabuf(mods) => crate::dmabuf::exportable(&self.gpu, w, h, mods).map_err(|e| format!("DMA-BUF export: {e}"))?,
        };
        let slot = Slot { tex, busy: Arc::new(AtomicBool::new(false)) };
        self.slots.push(slot.clone());
        Ok(Some(slot))
    }

    /// Starts a batch of kept layers, for a system that places them itself (see `Batch`). Whatever the GPU
    /// has finished meanwhile is collected first, without waiting.
    pub fn batch(&mut self) -> Batch<'_> {
        let failed = self.complete(false).err();
        self.batches += 1;
        let busy = self.enc.in_flight();
        Batch { rec: self.enc.recording(), r: self, scale: 1.0, visible: Vec::new(), reads: Vec::new(), scene: None, busy, failed, submitted: false }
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
                    self.finished.push(DrawnLayer { spec, image: Some(buf.image(w, h)) });
                }
                self.res.end_frame();
                if let Some(at) = self.submitted_at.take() {
                    let ms = at.elapsed().as_secs_f64() * 1000.0;
                    if let Some(s) = self.stats.as_mut() {
                        s.gpu_ms += ms;
                    }
                    if let Some(run) = &mut self.perf {
                        run.completed(ms);
                    }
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

    /// Draws `draw` on a transparent `width × height` point canvas at `scale` and returns the pixels
    /// (for PNGs, tests and tools).
    pub fn render_image(&mut self, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Result<Image, String> {
        self.complete(true)?;
        let (scale, w, h) = pixels(width, height, scale);
        let mut rec = self.enc.recording();
        let target = Texture::new(&self.gpu, w, h, Kind::Target, false)?;
        {
            let rect = IRect::new(0, 0, w as i32, h as i32);
            draw(&mut GpuCanvas::new(&mut rec, &mut self.res, target.clone(), rect, scale, Affine::scale(scale, scale)));
        }
        let buf = rec.read_back(&self.gpu, target)?;
        self.enc.run(rec)?;
        self.res.end_frame();
        Ok(buf.image(w, h))
    }

    fn tick_stats(&mut self, t0: std::time::Instant, shown: bool) {
        let Some(s) = self.stats.as_mut() else { return };
        let start = *s.since.get_or_insert(t0);
        s.frames += 1;
        s.shown += shown as u32;
        let span = start.elapsed().as_secs_f64();
        if span >= 2.0 {
            let (frames, shown) = (s.frames.max(1) as f64, s.shown.max(1) as f64);
            let mut line = format!(
                "gpu frames {:.0}/s, shown {:.0}/s, record {:.2} ms, submit+wait {:.2} ms",
                s.frames as f64 / span,
                s.shown as f64 / span,
                s.record_ms / frames,
                s.gpu_ms / shown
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
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    out: Slot,
    readback: Option<Rc<Buffer>>,
    w: u32,
    h: u32,
}

impl PendingFrame {
    /// The finished picture, once the GPU is done with it.
    fn finish(self) -> Option<Presented> {
        #[cfg(target_os = "linux")]
        if self.readback.is_none() {
            self.out.busy.store(true, Ordering::Release);
            return crate::dmabuf::DmabufFrame::of(&self.out.tex, self.out.busy.clone()).map(Presented::Dmabuf);
        }
        self.readback.map(|buf| Presented::Pixels(buf.image(self.w, self.h)))
    }
}

struct Placement {
    tex: Rc<Texture>,
    words: u32,
    geometry: Option<&'static [u8]>,
    translucent: bool,
}

/// Receives one frame's layers.
struct GpuCompositor<'a> {
    r: &'a mut Renderer,
    rec: &'a mut Recording,
    scale: f64,
    /// Each visible layer's texture and the words holding its placement, back to front.
    placements: Vec<Placement>,
    print: u64,
}

impl MeshCompositor for GpuCompositor<'_> {
    fn mesh_layer(&mut self, spec: &LayerSpec, geometry: &'static [u8], origin: Point, unit: f64, paint: &mut dyn FnMut(&mut dyn Canvas)) {
        let index = self.placements.len();
        self.layer(spec, paint);
        if let Some(placement) = self.placements.get_mut(index) {
            placement.geometry = Some(geometry);
            self.print = mix(mix(self.print, geometry.as_ptr() as u64), geometry.len() as u64);
            for v in [origin.x, origin.y, unit] {
                self.rec.data.words_f(&[v as f32]);
                self.print = mix(self.print, v.to_bits());
            }
        }
    }
}

impl Compositor for GpuCompositor<'_> {
    fn meshes(&mut self) -> Option<&mut dyn MeshCompositor> {
        Some(self)
    }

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
                let mut c = GpuCanvas::new(self.rec, &mut r.res, tex.clone(), rect, s, ctm);
                c.limit(IRect::new(1, 1, tw as i32 - 1, th as i32 - 1));
                draw(&mut c);
                c.print()
            };
            let same = spec.content_key.is_none() && old.is_some_and(|l| l.print == print && l.drawn_for == drawn_for && Rc::ptr_eq(&l.tex, &tex));
            if same {
                r.res.rewind(self.rec, mark, journal);
            } else {
                self.rec.steps.push(Step::Mips(tex.clone()));
                let generation = old.map_or(0, |l| l.generation + 1);
                r.layers.insert(spec.id, Layer { tex, key: spec.content_key, print, drawn_for, generation, seen: true });
                if let Some(st) = r.stats.as_mut() {
                    st.layer(spec.id, t0);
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
        for v in spec.transform.m.iter().flatten().copied().chain(quad).chain([spec.opacity, self.scale]) {
            self.rec.data.words_f(&[v as f32]);
        }
        let mut h = mix(self.print, l.generation);
        h = mix(h, Rc::as_ptr(&tex) as u64);
        for v in spec.transform.m.iter().flatten().chain(&[spec.opacity, b.x, b.y, b.width, b.height]) {
            h = mix(h, v.to_bits());
        }
        self.print = h;
        self.placements.push(Placement { tex, words, geometry: None, translucent: spec.opacity < 1.0 });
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
            r.abandon_recording();
            return Err(e);
        }
        let now = r.batches;
        r.exported.retain(|_, l| now - l.seen <= UNSEEN_BATCHES);
        let t0 = std::time::Instant::now();
        let shown = !self.reads.is_empty() || self.scene.is_some();
        let rec = std::mem::take(&mut self.rec);
        if shown {
            if let Err(e) = r.enc.submit(rec) {
                r.abandon_recording();
                return Err(e);
            }
            r.pending = std::mem::take(&mut self.reads);
            r.pending_frame = self.scene.take();
            r.submitted_at = Some(std::time::Instant::now());
        } else {
            r.enc.recycle(rec.data);
            if !self.busy {
                // Nothing to run (every recording was thrown away, or there was none): the caches move on.
                r.res.end_frame();
            }
        }
        if let Some(run) = &mut r.perf {
            run.batch(shown);
        }
        r.tick_stats(t0, shown);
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
            let mut c = GpuCanvas::new(&mut self.rec, &mut r.res, target.clone(), IRect::new(0, 0, w as i32, h as i32), s, ctm);
            draw(&mut c);
            c.print()
        };
        let l = r.exported.get_mut(spec.id).unwrap();
        if spec.content_key.is_none() && fits && l.print == print && l.drawn_for == drawn_for {
            // The same drawing as last time: nothing to run or hand over.
            r.res.rewind(&mut self.rec, mark, journal);
            return Ok(None);
        }
        (l.key, l.print, l.drawn_for) = (spec.content_key, print, drawn_for);
        self.rec.resolve(target, &out, true);
        self.rec.steps.push(Step::Readback(out, buf.clone()));
        if let Some(st) = r.stats.as_mut() {
            st.layer(spec.id, t0);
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
            self.r.abandon_recording();
        }
    }
}
