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
use crate::frame::{Cmd, Encoder, MeshDraw, Readback, Recording, Step};
use crate::mem::{Buffer, Kind, Texture};
use crate::mesh::Mesh;
use crate::pipes::Pipes;

/// Where finished frames go.
#[derive(Clone, Debug, PartialEq)]
pub enum Output {
    /// Copied back to the CPU (works everywhere).
    Pixels,
    /// Request a shared Core Animation surface, falling back to pixels on unsupported devices.
    #[cfg(target_os = "macos")]
    Surface,
    /// Left in GPU memory and exported as a DMA-BUF with one of these modifiers (Linux).
    #[cfg(target_os = "linux")]
    Dmabuf(Vec<u64>),
}

pub enum Presented {
    /// Premultiplied RGBA, rows top to bottom.
    Pixels(Image),
    #[cfg(target_os = "macos")]
    Surface(crate::SurfaceFrame),
    #[cfg(target_os = "linux")]
    Dmabuf(crate::dmabuf::DmabufFrame),
}

struct Layer {
    painted: Option<IRect>,
    tex: Rc<Texture>,
    key: Option<u64>,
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
    readback: Readback,
    key: Option<u64>,
    print: u64,
    drawn_for: (f64, f64, f64),
    /// The batch it was last part of.
    seen: u64,
}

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
    scene_scale: Option<f64>,
    drop_hover: bool,
    accum: Option<Rc<Texture>>,
    depth: Option<Rc<Texture>>,
    multisample: Option<Rc<Texture>>,
    meshes: HashMap<(usize, usize), Rc<Mesh>>,
    #[cfg(target_os = "macos")]
    surface_failed: bool,
    #[cfg(target_os = "linux")]
    dmabuf_scale: f64,
    last_crop: Option<IRect>,
    slots: Vec<Slot>,
    /// One free DMA-BUF from the previous crop size, for alternating sizes.
    #[cfg(target_os = "linux")]
    spare: Option<Slot>,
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

const MAX_SLOTS: usize = 6;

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
            scene_scale: None,
            drop_hover: false,
            accum: None,
            depth: None,
            multisample: None,
            meshes: HashMap::new(),
            #[cfg(target_os = "macos")]
            surface_failed: false,
            #[cfg(target_os = "linux")]
            dmabuf_scale: 1.0,
            last_crop: None,
            slots: Vec::new(),
            #[cfg(target_os = "linux")]
            spare: None,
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

    fn release_attachments(&mut self) {
        self.accum = None;
        self.depth = None;
        self.multisample = None;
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
        self.retired.retain(|s| s.busy.load(Ordering::Acquire));
        if self.scene_scale.replace(scale).is_some_and(|old| old != scale) {
            // Let go before allocating at the new scale. Holding both sets through
            // recording can double the attachment cost during a continuous resize.
            self.res.discard_previous_scale();
            self.release_attachments();
            self.readback = None;
            self.last_crop = None;
            #[cfg(target_os = "macos")]
            self.slots.clear();
            self.last_print = 0;
        }
        for l in self.layers.values_mut() {
            l.seen = false;
        }
        let (mark, journal) = (rec.mark(), self.res.journal());
        let mut comp = GpuCompositor {
            r: self, rec, scale, placements: Vec::new(),
            live: *output != Output::Pixels,
            print: 0xCBF2_9CE4_8422_2325 ^ (w as u64) << 32 ^ h as u64,
        };
        if !scene(&mut comp) {
            self.res.rewind(rec, mark, journal);
            self.layers.clear();
            self.last_print = 0;
            return Ok(None);
        }
        let GpuCompositor { placements, print, .. } = comp;
        self.layers.retain(|_, l| l.seen);
        let changed = print != self.last_print || self.slots_for.as_ref().is_none_or(|(_, _, kind)| kind != output);
        if !changed && rec.steps.len() == mark.steps {
            #[cfg(target_os = "linux")]
            self.spare.take();
            return Ok(None);
        }
        let has_mesh = placements.iter().any(|p| p.geometry.is_some());
        let mut commands = Vec::with_capacity(placements.len());
        for Placement { vinyl, tex, words, geometry, mode, clip } in placements {
            let mesh = if let Some(data) = geometry {
                let id = (data.as_ptr() as usize, data.len());
                if let std::collections::hash_map::Entry::Vacant(entry) = self.meshes.entry(id) {
                    entry.insert(Rc::new(Mesh::upload(&self.gpu, data)?));
                }
                Some(self.meshes[&id].clone())
            } else {
                None
            };
            commands.push(Cmd::Composite { vinyl, tex, words, mesh, mode, clip });
        }
        // Keep the original viewport and fragment coordinates. Moving the viewport even
        // by whole pixels changes floating point interpolation along the mesh edges.
        let shared = match output {
            Output::Pixels => false,
            #[cfg(target_os = "linux")]
            Output::Dmabuf(_) => true,
            #[cfg(target_os = "macos")]
            Output::Surface => self.gpu.metal_objects && !self.surface_failed,
        };
        let full = IRect::new(0, 0, w as i32, h as i32);
        let bounds = if !self.drop_hover {
            crate::crop::projected_bounds(&commands, &rec.data.words, full)
        } else {
            full
        };
        let crop = if shared { crate::crop::crop(bounds, full, self.last_crop) } else { full };
        // Keep alignment padding out of the crop hysteresis. Otherwise each
        // shift can add another few pixels to the previous frame's width.
        #[cfg(target_os = "linux")]
        let next_crop = shared.then_some(crop);
        #[cfg(target_os = "linux")]
        let crop = if shared { crate::crop::align_to_surface(crop, full, self.dmabuf_scale) } else { crop };
        let slot = self.slot(crop.width() as u32, crop.height() as u32, output);
        #[cfg(target_os = "macos")]
        let (slot, crop) = match slot {
            Err(e) if shared => {
                self.surface_failed = true;
                eprintln!("media-overlay: IOSurface unavailable ({e}), using pixel readback");
                (self.slot(w, h, output), full)
            }
            result => (result, crop),
        };
        let Some(out) = slot? else {
            // Changes recorded above have not actually been painted.
            self.res.rewind(rec, mark, journal);
            self.layers.clear();
            self.last_print = 0;
            return Ok(None);
        };
        #[cfg(target_os = "macos")]
        let next_crop = shared.then_some(crop);
        self.last_crop = next_crop;
        let region = crate::Region { x: crop.x0 as u32, y: crop.y0 as u32, width: w, height: h };
        // Pixel readback still returns a full window. Only the intermediate color,
        // depth and MSAA attachments need to reach the last projected pixel.
        let end = if shared { crop } else { bounds };
        let (scene_w, scene_h) = (
            crate::crop::attachment(end.x1 as u32, w, self.accum.as_ref().map(|t| t.width)),
            crate::crop::attachment(end.y1 as u32, h, self.accum.as_ref().map(|t| t.height)),
        );
        let (w, h) = (out.tex.width, out.tex.height);
        let accum = match &self.accum {
            Some(a) if a.width == scene_w && a.height == scene_h => a.clone(),
            _ => {
                // The previous submission has finished. Release the entire old set
                // before allocating replacements, especially the multisampled color.
                self.release_attachments();
                let a = Texture::new(&self.gpu, scene_w, scene_h, Kind::Target, false)?;
                self.accum = Some(a.clone());
                a
            }
        };
        rec.clear(&accum, (0, 0));
        let pass = rec.pass(&accum, (0, 0));
        if has_mesh {
            if self.depth.is_none() {
                if self.gpu.mesh_samples != ash::vk::SampleCountFlags::TYPE_1 {
                    self.multisample = Some(Texture::new(&self.gpu, scene_w, scene_h, Kind::Multisample, false)?);
                }
                self.depth = Some(Texture::new(&self.gpu, scene_w, scene_h, Kind::Depth, false)?);
            }
            pass.depth = self.depth.clone();
            pass.multisample = self.multisample.clone();
        } else {
            self.depth = None;
            self.multisample = None;
        }
        pass.cmds = commands;
        if crop != full || (scene_w, scene_h) != (w, h) {
            pass.crop = Some((ash::vk::Rect2D {
                offset: ash::vk::Offset2D { x: region.x as i32, y: region.y as i32 },
                extent: ash::vk::Extent2D { width: w.min(scene_w), height: h.min(scene_h) },
            }, ash::vk::Extent2D { width: region.width, height: region.height }));
        }
        // The drop preview needs transparent pixels beyond the usual tight crop.
        if self.drop_hover {
            GpuCanvas::blur_target(rec, &mut self.res, &accum, full, 5.0 * scale);
        }
        rec.resolve(accum, &out.tex, true).origin = (crop.x0, crop.y0);
        let readback = match output {
            #[cfg(target_os = "macos")]
            Output::Surface if out.tex.surface.is_some() => None,
            #[cfg(target_os = "linux")]
            Output::Dmabuf(_) => {
                rec.steps.push(Step::Release(out.tex.clone()));
                None
            }
            _ => {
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
        };
        self.last_print = print;
        if let Some(s) = self.stats.as_mut() {
            s.record_ms += t0.elapsed().as_secs_f64() * 1000.0;
        }
        Ok(Some(PendingFrame {
            out, readback, w, h,
            region,
        }))
    }

    // Layer keys are updated while recording, before their textures are painted.
    fn abandon_recording(&mut self) {
        self.res.abandon();
        self.exported.clear();
        self.layers.clear();
        self.last_print = 0;
    }

    /// The window is hidden. Keep the device and any independent panel or icon alive.
    /// In-flight commands own their textures until their fence signals.
    #[cfg(target_os = "macos")]
    pub fn release_scene(&mut self) {
        self.layers.clear();
        self.pending_frame = None;
        self.presented = None;
        self.meshes.clear();
        self.slots.clear();
        self.slots_for = None;
        self.last_crop = None;
        self.release_attachments();
        self.readback = None;
        self.last_print = 0;
    }

    #[cfg(target_os = "linux")]
    pub fn set_drop_hover(&mut self, active: bool) {
        if self.drop_hover != active {
            self.drop_hover = active;
            self.last_crop = None;
            self.show_next_frame();
        }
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
        // Check capacity only after projection. Even when every current image
        // is busy, a resize or a different crop can use a different pool.
        let changed = self.slots_for.as_ref().is_none_or(|(width, height, kind)| (*width, *height, kind) != (w, h, output));
        #[cfg(target_os = "linux")]
        let reuse = self.spare.take().filter(|s| (s.tex.width, s.tex.height) == (w, h));
        if changed {
            #[cfg(target_os = "linux")]
            let alternating = matches!(output, Output::Dmabuf(_)) && self.last_crop.is_some()
                && self.slots_for.as_ref().is_some_and(|(_, _, kind)| kind == output);
            #[cfg(target_os = "linux")]
            if alternating {
                self.spare = self.slots.iter().find(|s| !s.busy.load(Ordering::Acquire)).cloned();
            }
            self.retired.extend(self.slots.drain(..).filter(|s| s.busy.load(Ordering::Acquire)));
            #[cfg(target_os = "linux")]
            if alternating {
                self.slots.extend(reuse);
            }
            self.slots_for = Some((w, h, output.clone()));
            // A new kind of output shows the next frame whatever it is.
            self.last_print = 0;
        }
        if let Some(s) = self.slots.iter().find(|s| {
            #[cfg(target_os = "macos")]
            if let Some(surface) = &s.tex.surface {
                return !surface.is_in_use();
            }
            !s.busy.load(Ordering::Acquire)
        }) {
            return Ok(Some(s.clone()));
        }
        if self.slots.len() >= MAX_SLOTS {
            return Ok(None);
        }
        let tex = match output {
            #[cfg(target_os = "macos")]
            Output::Surface if self.gpu.metal_objects && !self.surface_failed => {
                Texture::new(&self.gpu, w, h, Kind::Surface, false)?
            }
            #[cfg(target_os = "macos")]
            Output::Surface => Texture::new(&self.gpu, w, h, Kind::Output, false)?,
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

    /// Arrange a wakeup off the main thread when the current submission finishes.
    #[cfg(target_os = "macos")]
    pub fn notify_when_ready(&mut self, wake: fn()) -> bool {
        self.enc.notify(wake)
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

    /// Drain finished view images and the newest scene together. An earlier
    /// scene can be ready even while the next batch is already in flight.
    pub fn collect_batch(&mut self, wait: bool) -> Result<(Vec<DrawnLayer>, Option<Presented>), String> {
        self.complete(wait)?;
        Ok((std::mem::take(&mut self.finished), self.presented.take()))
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
                for (spec, readback) in self.pending.drain(..) {
                    self.finished.push(DrawnLayer { spec, image: Some(readback.image(&mut self.enc)?) });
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
        buf.image(&mut self.enc)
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
    region: crate::Region,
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
            return crate::dmabuf::DmabufFrame::of(&self.out.tex, self.region, self.out.busy.clone()).map(Presented::Dmabuf);
        }
        #[cfg(target_os = "macos")]
        if let Some(surface) = &self.out.tex.surface {
            return Some(Presented::Surface(crate::SurfaceFrame::new(surface, self.region)));
        }
        self.readback.map(|buf| Presented::Pixels(buf.image(self.w, self.h)))
    }
}

struct Placement {
    vinyl: bool,
    clip: Option<IRect>,
    tex: Rc<Texture>,
    words: u32,
    geometry: Option<&'static [u8]>,
    mode: MeshDraw,
}

/// Receives one frame's layers.
struct GpuCompositor<'a> {
    r: &'a mut Renderer,
    rec: &'a mut Recording,
    scale: f64,
    /// Each visible layer's texture and the words holding its placement, back to front.
    placements: Vec<Placement>,
    live: bool,
    print: u64,
}

impl MeshCompositor for GpuCompositor<'_> {
    fn mesh_layer(&mut self, spec: &LayerSpec, geometry: &'static [u8], origin: Point, unit: f64, paint: &mut dyn FnMut(&mut dyn Canvas)) {
        let index = self.placements.len();
        self.paint_layer(spec, paint, Footprint::Unbounded, Kind::Target, None);
        if let Some(placement) = self.placements.get_mut(index) {
            placement.geometry = Some(geometry);
            placement.clip = None;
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
        let footprint = if self.live { plane_footprint(spec, self.scale) } else { Footprint::Unbounded };
        self.paint_layer(spec, draw, footprint, Kind::Target, None);
    }

    fn vinyl_layer(&mut self, spec: &LayerSpec, material: &overlay_draw::VinylMaterial, draw: &mut dyn FnMut(&mut dyn Canvas)) {
        // Coarse mips can span both the grooved band and the rim bead,
        // which share a signed channel. Apply lighting before filtering in that case.
        let footprint = plane_footprint(spec, self.scale);
        let Some(lit_key) = spec.content_key else { return self.layer(spec, draw) };
        if footprint != Footprint::Near || self.scale < 1.0 {
            return self.layer(spec, draw);
        }
        // Keep the original lighting precision for idle-frame detection.
        // Only the cut and clear/black choice affect the cached channels.
        self.print = mix(self.print, lit_key);
        let spec = spec.clone().key(mix(material.table_id, material.picture as u64));
        let footprint = if self.live { footprint } else { Footprint::Unbounded };
        self.paint_layer(&spec, draw, footprint, Kind::Target, Some(material));
    }

    fn shapes(&mut self, spec: &LayerSpec, shapes: &[(overlay_draw::Path, overlay_draw::Color)]) {
        let mut draw = |c: &mut dyn Canvas| {
            for (path, color) in shapes {
                overlay_draw::canvas::fill(c, path, *color);
            }
        };
        if self.live && spec.content_key.is_none() && self.r.res.supports_ink()
            && shapes.iter().all(|(_, c)| c.r == c.g && c.g == c.b)
        {
            self.paint_layer(spec, &mut draw, plane_footprint(spec, self.scale), Kind::Ink, None);
        } else {
            self.layer(spec, &mut draw);
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Footprint {
    Near,
    Minified,
    Unbounded,
}

impl Footprint {
    fn mip_levels(self, keyed: bool) -> u32 {
        // Kept planes may be supersampled 1.5×. Four levels cover the
        // near bound (1.75 × 1.5 texels) with room for trilinear filtering.
        match (self, keyed) {
            (Self::Near, false) => 2,
            (Self::Near, true) | (Self::Minified, false) => 4,
            _ => u32::MAX,
        }
    }
}

/// Bound the largest texture footprint over the entire quad.
fn plane_footprint(spec: &LayerSpec, scale: f64) -> Footprint {
    let m = &spec.transform.m;
    let [a, b, _, p] = m[0];
    let [c, d, _, q] = m[1];
    let [e, f, _, r] = m[3];
    let det = a * (d * r - q * f) - b * (c * r - q * e) + p * (c * f - d * e);
    let mut max_w: f64 = 0.;
    let mut norm_sq: f64 = 0.;
    let bounds = spec.bounds;
    let pad = (2 * LAYER_STEP + 3) as f64 / scale;
    // The inverse Jacobian is w / det times a matrix of affine functions. Bound
    // both factors at the corners using the Frobenius norm for the matrix.
    for x in [bounds.min_x() - pad, bounds.max_x() + pad] {
        for y in [bounds.min_y() - pad, bounds.max_y() + pad] {
            let w = p * x + q * y + r;
            if w <= 0.001 {
                return Footprint::Unbounded;
            }
            let u = a * x + c * y + e;
            let v = b * x + d * y + f;
            let terms = [d * w - q * v, q * u - c * w, p * v - b * w, a * w - p * u];
            norm_sq = norm_sq.max(terms.iter().map(|n| n * n).sum());
            max_w = max_w.max(w);
        }
    }
    let footprint_sq = norm_sq * max_w * max_w / (det * det);
    if footprint_sq < 1.75 * 1.75 {
        Footprint::Near
    } else if footprint_sq < 16. {
        Footprint::Minified
    } else {
        Footprint::Unbounded
    }
}

// Fill scissors already include shadows and antialiasing. Ignore intermediate
// passes and keep the full quad for shaders that can write anywhere.
fn painted_region(steps: &[Step], tex: &Rc<Texture>) -> Option<IRect> {
    let mut bounds = IRect::EMPTY;
    for step in steps {
        let Step::Pass(p) = step else { continue };
        if !Rc::ptr_eq(&p.target, tex) { continue }
        for cmd in &p.cmds {
            let Cmd::Fill { scissor: [x, y, right, bottom], .. } = *cmd else { return None };
            bounds = bounds.union(&IRect::new(x, y, right, bottom).offset(-p.origin.0, -p.origin.1));
        }
    }
    let full = IRect::new(0, 0, tex.width as i32, tex.height as i32);
    let padded = bounds.outset(24).intersect(&full);
    (!bounds.is_empty() && padded != full).then_some(padded)
}

// Leave the original vertices and UV interpolation intact. At up to 1.75x
// minification (2.625x for supersampled art) the 24-texel border comfortably
// covers the mip filter. Steeper projections retain the whole texture.
fn projected_clip(spec: &LayerSpec, rect: IRect, density: f64, scale: f64, footprint: Footprint) -> Option<IRect> {
    if footprint != Footprint::Near { return None }
    let project = |(x, y): (i32, i32)| {
        let p = spec.transform.apply(Point {
            x: spec.bounds.x + (x - 1) as f64 / density,
            y: spec.bounds.y + (y - 1) as f64 / density,
        });
        Point { x: p.x * scale, y: p.y * scale }
    };
    let IRect { x0, y0, x1, y1 } = rect;
    let r = IRect::covering([(x0, y0), (x1, y0), (x0, y1), (x1, y1)].map(project));
    (!r.is_empty()).then(|| r.outset(2))
}

impl Layer {
    fn reusable(&self, key: u64, drawn_for: (f64, f64, f64), levels: u32) -> bool {
        self.key == Some(key)
            && self.drawn_for == drawn_for
            && self.tex.format == ash::vk::Format::R16G16B16A16_SFLOAT
            && self.tex.mips >= levels.min(crate::mem::mip_levels(self.tex.width, self.tex.height))
    }
}

impl GpuCompositor<'_> {
    fn paint_layer(&mut self, spec: &LayerSpec, draw: &mut dyn FnMut(&mut dyn Canvas), footprint: Footprint, kind: Kind, vinyl: Option<&overlay_draw::VinylMaterial>) {
        let b = spec.bounds;
        if spec.opacity <= 0.001 || b.width <= 0.0 || b.height <= 0.0 {
            return;
        }
        let levels = footprint.mip_levels(spec.content_key.is_some());
        let mut s = self.scale;
        if spec.content_key.is_some() && b.width.max(b.height) * s * SUPERSAMPLE <= SUPERSAMPLE_LIMIT {
            s *= SUPERSAMPLE;
        }
        // One transparent pixel round the content, so the quad's edges fade when it is tilted.
        let (tw, th) = ((b.width * s).ceil() as u32 + 2, (b.height * s).ceil() as u32 + 2);
        let drawn_for = (b.width, b.height, s);
        let r = &mut *self.r;
        let old = r.layers.get(spec.id);
        let reuse = spec.content_key.zip(old).is_some_and(|(key, layer)| layer.reusable(key, drawn_for, levels));
        if !reuse {
            // A layer that grows or shrinks by a pixel as it moves keeps its texture: sizes go up in steps.
            let fits = |t: &Texture| {
                (t.format == ash::vk::Format::R16G16_SFLOAT) == (kind == Kind::Ink)
                    && t.width >= tw && t.height >= th && t.width <= tw + 2 * LAYER_STEP && t.height <= th + 2 * LAYER_STEP
                    && t.mips == levels.min(crate::mem::mip_levels(t.width, t.height))
            };
            let tex = match old {
                Some(l) if fits(&l.tex) => l.tex.clone(),
                _ => match Texture::with_levels(&r.gpu, tw.next_multiple_of(LAYER_STEP), th.next_multiple_of(LAYER_STEP), kind, levels) {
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
                c.bake_vinyl = vinyl.is_some();
                draw(&mut c);
                c.print()
            };
            let same = spec.content_key.is_none() && old.is_some_and(|l| l.print == print && l.drawn_for == drawn_for && Rc::ptr_eq(&l.tex, &tex));
            if same {
                r.res.rewind(self.rec, mark, journal);
            } else {
                let painted = painted_region(&self.rec.steps[mark.steps..], &tex);
                self.rec.steps.push(Step::Mips(tex.clone()));
                let generation = old.map_or(0, |l| l.generation + 1);
                r.layers.insert(spec.id, Layer { painted, tex, key: spec.content_key, print, drawn_for, generation, seen: true });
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
        if let Some(material) = vinyl {
            // Map UVs back to points, including the border and allocation padding.
            self.rec.data.words_f(&[(tex.width as f64 * px) as f32, (tex.height as f64 * px) as f32,
                (b.width * 0.5 + px) as f32, (b.height * 0.5 + px) as f32]);
            self.rec.data.vinyl_params(material);
        }
        self.print = h;
        let mode = if spec.opacity < 1.0 {
            MeshDraw::Faded
        } else if self.live && spec.opacity == 1.0 {
            MeshDraw::OpaqueRuns
        } else {
            MeshDraw::Standard
        };
        let clip = if self.live { l.painted.and_then(|r| projected_clip(spec, r, s, self.scale, footprint)) } else { None };
        self.placements.push(Placement { vinyl: vinyl.is_some(), tex, words, geometry: None, mode, clip });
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

    /// The Wayland surface scale excludes application zoom. The cropped
    /// DMA-BUF subsurface is positioned in integral surface coordinates.
    #[cfg(target_os = "linux")]
    pub fn set_dmabuf_scale(&mut self, scale: f64) {
        if self.r.dmabuf_scale != scale {
            self.r.dmabuf_scale = scale;
            self.r.last_crop = None;
            self.r.show_next_frame();
        }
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
            let readback = Readback::new(&r.gpu, w, h)?;
            r.exported.insert(spec.id, Exported { target, readback, key: None, print: 0, drawn_for: (0.0, 0.0, 0.0), seen: now });
        }
        let l = &r.exported[spec.id];
        let (target, readback) = (l.target.clone(), l.readback.clone());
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
        readback.record(&mut self.rec, target, true);
        if let Some(st) = r.stats.as_mut() {
            st.layer(spec.id, t0);
        }
        Ok(Some(readback))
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

#[test]
fn dynamic_planes_keep_the_full_mip_chain_when_minified_or_edge_on() {
    use overlay_core::geom::Rect;
    use overlay_draw::Transform3D;

    let layer = LayerSpec::new("test", Rect::new(0., 0., 320., 320.));
    assert_eq!(plane_footprint(&layer, 2.), Footprint::Near);
    assert_eq!(plane_footprint(&layer.clone().transform(Transform3D::scale(0.1, 0.1)), 2.), Footprint::Unbounded);
    let edge = Transform3D::rotate(89_f64.to_radians(), 1., 0., 0.);
    assert_eq!(plane_footprint(&layer.clone().transform(edge), 2.), Footprint::Unbounded);
    let crossing = edge.then(&Transform3D::perspective(100.));
    assert_eq!(plane_footprint(&layer.transform(crossing), 2.), Footprint::Unbounded);
}

#[test]
fn plane_clip_accounts_for_texture_border_density_and_minification() {
    use overlay_core::geom::Rect;
    use overlay_draw::Transform3D;

    let spec = LayerSpec::new("test", Rect::new(12., 10., 240., 220.));
    let ink = IRect::new(31, 61, 301, 361);
    assert_eq!(projected_clip(&spec, ink, 3., 2., plane_footprint(&spec, 2.)), Some(IRect::new(42, 58, 226, 262)));
    let small = spec.transform(Transform3D::scale(0.1, 0.1));
    assert_eq!(projected_clip(&small, ink, 3., 2., plane_footprint(&small, 2.)), None);
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn dmabuf_matches_full_live_scene() {
    use overlay_core::{Model, NullMedia, SilentAudio, Vector};
    use overlay_core::geom::Rect;
    use overlay_draw::scene::draw_overlay;

    let mut r = Renderer::new().unwrap();
    let modifiers = r.dmabuf_modifiers();
    if modifiers.is_empty() { return }
    let output = Output::Dmabuf(modifiers);
    let mut model = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    for _ in 0..30 {
        model.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    let size = overlay_core::platform::window_size();
    for (scale, vinyl, tilt) in [(1., true, 0.), (1.25, true, 0.24), (1.5, false, -0.3), (2., true, 0.1)] {
        model.vinyl = vinyl;
        model.tilt_x.x = tilt;
        model.bob = Size::new(tilt * 160., tilt * 75.);
        let mut render = |full: bool| {
            let mut batch = r.batch();
            batch.set_dmabuf_scale(scale);
            assert!(batch.frame(size, scale, &output, |c| {
                draw_overlay(&model, c, size);
                // Transparent corner quads force a full viewport with identical live pipelines.
                if full {
                    for (id, x, y) in [("nw", 0., 0.), ("se", size.width - 1., size.height - 1.)] {
                        c.layer(&LayerSpec::new(id, Rect::new(x, y, 1., 1.)), &mut |_| {});
                    }
                }
                true
            }).unwrap());
            // Copy before ownership passes to the external queue.
            let Some(Step::Release(tex)) = batch.rec.steps.pop() else { panic!("missing release") };
            let buf = Rc::new(Buffer::new(&batch.r.gpu, u64::from(tex.width * tex.height * 4), ash::vk::BufferUsageFlags::TRANSFER_DST).unwrap());
            batch.rec.steps.push(Step::Readback(tex.clone(), buf.clone()));
            batch.rec.steps.push(Step::Release(tex));
            batch.submit().unwrap();
            let Some(Presented::Dmabuf(f)) = r.presented(true).unwrap() else { panic!("missing export") };
            let a = r.accum.as_ref().unwrap();
            assert!(f.region.x + f.width <= a.width && f.region.y + f.height <= a.height);
            if !full {
                assert!(a.width < f.region.width);
            }
            (buf.image(f.width, f.height), f.region)
        };
        let (part, pos) = render(false);
        let (reference, _) = render(true);
        assert_eq!((pos.width, pos.height), (reference.width, reference.height));
        assert!(part.width < pos.width);
        let mut expanded = vec![0; reference.pixels.len()];
        for (y, row) in part.pixels.chunks_exact(part.width as usize * 4).enumerate() {
            let start = ((pos.y as usize + y) * pos.width as usize + pos.x as usize) * 4;
            expanded[start..start + row.len()].copy_from_slice(row);
        }
        assert_eq!(expanded.iter().zip(reference.pixels.iter()).filter(|(a, b)| a != b).count(), 0);
        let Some(Presented::Pixels(img)) = r.frame(size, scale, &Output::Pixels, |c| {
            draw_overlay(&model, c, size);
            true
        }).unwrap() else { panic!("missing pixel fallback") };
        assert_eq!((img.width, img.height), (pos.width, pos.height));
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn dmabuf_motion_reuses_released_slots_and_respects_held_frames() {
    use overlay_core::geom::Rect;
    use overlay_draw::{Color, Path, Transform3D};

    let mut r = Renderer::new().unwrap();
    let modifiers = r.dmabuf_modifiers();
    if modifiers.is_empty() { return }
    let output = Output::Dmabuf(modifiers);
    let size = Size::new(660., 360.);
    let draw = |r: &mut Renderer, x| {
        r.frame(size, 1.25, &output, |c| {
            let bounds = Rect::new(0., 0., 48., 48.);
            let spec = LayerSpec::new("moving", bounds).key(1).transform(Transform3D::translate(x, 50., 0.));
            c.layer(&spec, &mut |canvas| overlay_draw::canvas::fill(canvas, &Path::rect(bounds), Color::rgb(1., 0., 0.)));
            true
        }).unwrap()
    };
    let mut held: Vec<crate::dmabuf::DmabufFrame> = Vec::new();
    for i in 0..MAX_SLOTS {
        let Some(Presented::Dmabuf(f)) = draw(&mut r, 20. + 80. * i as f64) else { panic!("missing frame") };
        if let Some(prev) = held.last() {
            assert!(prev.region.x < f.region.x);
            assert_eq!((prev.width, prev.height), (f.width, f.height));
        }
        held.push(f);
    }
    assert!(draw(&mut r, 550.).is_none());
    let last = held.pop().unwrap();
    let released = last.release.0.clone();
    drop(last);
    let Some(Presented::Dmabuf(next)) = draw(&mut r, 550.) else { panic!("missing retry") };
    assert!(Arc::ptr_eq(&released, &next.release.0));
    drop(next);
    assert!(draw(&mut r, 550.).is_none());
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn dmabuf_pool_follows_resizes_and_reuses_alternating_crops() {
    use overlay_core::geom::Rect;
    use overlay_draw::{Color, Path};

    let mut r = Renderer::new().unwrap();
    let modifiers = r.dmabuf_modifiers();
    if modifiers.is_empty() { return }
    let output = Output::Dmabuf(modifiers);
    let mut draw = |width, layer_width, height| {
        r.show_next_frame();
        let frame = r.frame(Size::new(width, 360.), 1., &output, |c| {
            let bounds = Rect::new(0., 0., layer_width, height);
            c.layer(&LayerSpec::new("resizing", bounds), &mut |canvas| {
                overlay_draw::canvas::fill(canvas, &Path::rect(bounds), Color::rgb(1., 0., 0.));
            });
            true
        }).unwrap();
        let Some(Presented::Dmabuf(f)) = frame else { panic!("blocked at {width} with layer {layer_width}") };
        f
    };
    let held: Vec<_> = (0..MAX_SLOTS).map(|_| draw(660., 660., 360.)).collect();
    assert_eq!(draw(720., 720., 360.).width, 720);
    drop(held);
    let small = draw(660., 48., 48.).release.0.clone();
    let large = draw(660., 260., 48.).release.0.clone();
    for _ in 0..3 {
        assert!(Arc::ptr_eq(&small, &draw(660., 48., 48.).release.0));
        assert!(Arc::ptr_eq(&large, &draw(660., 260., 48.).release.0));
    }
}

#[test]
fn spinning_vinyl_relights_without_repainting_the_pressing() {
    use overlay_core::{Model, NullMedia, RecordState, SilentAudio};
    use overlay_draw::scene::draw_overlay;

    let mut r = Renderer::new().expect("Vulkan GPU");
    let mut m = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    m.vinyl = true;
    m.picture_disc = true;
    m.record = RecordState::MUSIC;
    let size = overlay_core::platform::window_size();
    let draw = |r: &mut Renderer, m: &Model| {
        r.frame(size, 1., &Output::Pixels, |comp| {
            draw_overlay(m, comp, size);
            true
        }).unwrap()
    };
    assert!(draw(&mut r, &m).is_some());
    for i in 1..=12 {
        m.disc_angle += 0.02;
        m.tilt_x.x = i as f64 * 0.25;
        m.tilt_y.x = i as f64 * -0.5;
        assert!(draw(&mut r, &m).is_some());
        for id in ["record-surface", "record-print", "record-label"] {
            assert_eq!(r.layers[id].generation, 0, "{id} repainted at frame {i}");
        }
    }
    // A mounted deck has a fixed transform. The normal alone must relight
    // the grooves, even when every texture and placement stays the same.
    m.dock = overlay_core::Dock::Mounted;
    let Some(Presented::Pixels(a)) = draw(&mut r, &m) else { panic!("mounted frame") };
    m.tilt_y.x += 5.;
    let Some(Presented::Pixels(b)) = draw(&mut r, &m) else { panic!("relit frame") };
    assert!(a.pixels != b.pixels);
    m.light.ambient = 0.4;
    draw(&mut r, &m);
    m.light.ambient = 0.40000004;
    assert!(draw(&mut r, &m).is_none(), "imperceptible ambient drift woke an idle frame");
    m.light.direction.x += 0.3;
    assert!(draw(&mut r, &m).is_some());
    assert_eq!(r.layers["record-surface"].generation, 0);
    assert!(draw(&mut r, &m).is_none());
    m.picture_disc = false;
    assert!(draw(&mut r, &m).is_some());
    assert_eq!(r.layers["record-surface"].generation, 1);
    m.info.title.push('!');
    assert!(draw(&mut r, &m).is_some());
    assert_eq!(r.layers["record-surface"].generation, 2);

    // At icon scale, light the full-resolution vinyl before mip filtering.
    m.menubar.x = 0.85;
    assert!(draw(&mut r, &m).is_some());
    assert_eq!(r.layers["record-surface"].generation, 3);
    m.tilt_y.x += 2.;
    assert!(draw(&mut r, &m).is_some());
    assert_eq!(r.layers["record-surface"].generation, 4);
}

#[test]
fn smaller_attachments_preserve_full_readback_and_transparent_margins() {
    use overlay_core::geom::Rect;
    use overlay_draw::{Color, Path, Transform3D};

    // Leave more than two 128 px allocation blocks beyond the square on
    // both axes, even at 1×, so macOS also shrinks the previous full target.
    let size = Size::new(660., 512.);
    let mut renderer = Renderer::new().unwrap();
    for scale in [1.0, 1.25, 2.0] {
        let mut render = |force_full| {
            let result = renderer.frame(size, scale, &Output::Pixels, |c| {
                let bounds = Rect::new(0., 0., 48., 48.);
                let spec = LayerSpec::new("square", bounds).key(1).transform(Transform3D::translate(48., 50., 0.));
                c.layer(&spec, &mut |canvas| overlay_draw::canvas::fill(canvas, &Path::rect(bounds), Color::rgb(1., 0., 0.)));
                if force_full {
                    c.layer(&LayerSpec::new("corner", Rect::new(size.width - 1., size.height - 1., 1., 1.)), &mut |_| {});
                }
                true
            }).unwrap();
            let Some(Presented::Pixels(img)) = result else { panic!("missing pixels") };
            let a = renderer.accum.as_ref().unwrap();
            assert_eq!(a.width < img.width, !force_full);
            assert_eq!(a.height < img.height, !force_full);
            img
        };
        let reference = render(true);
        let got = render(false);
        assert_eq!((got.width, got.height), (reference.width, reference.height));
        assert!(got.pixels == reference.pixels);
    }
}
