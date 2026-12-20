//! One frame's work, recorded on the CPU and then encoded into a single command buffer.
//!
//! Drawing calls append data (segments, cells, quads, draws, words) and steps (render passes into a
//! target, mipmap builds, copies back to the CPU). At the end the data goes up in five storage buffers and
//! the steps become commands, with the image layout changes each needs in between.

use std::rc::Rc;

use ash::vk;
use bytemuck::{Pod, Zeroable};

use crate::cells::Scratch;
use crate::irect::IRect;
use crate::device::{Gpu, SamplerKind};
use crate::mem::{range, Buffer, Kind, Texture};
use crate::pipes::{FillBlend, Pipes};

pub const NONE: u32 = u32::MAX;

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, Pod, Zeroable)]
pub struct CellRec {
    pub seg_off: u32,
    pub seg_count: u32,
    pub backdrop: u32,
    pub rows: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, Pod, Zeroable)]
pub struct Inst {
    pub x: i32,
    pub y: i32,
    pub cell: u32,
    pub draw: u32,
}

/// Paint kinds, as `fill.frag` numbers them.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u32)]
pub enum PaintKind {
    #[allow(dead_code)] // written by the shader's default branch: a draw record left zeroed is solid
    Solid = 0,
    Linear = 1,
    Radial = 2,
    Conic = 3,
    Image = 4,
    Mask = 5,
    Vinyl = 6,
}

#[repr(C)]
#[derive(Clone, Copy, Default, Debug, Pod, Zeroable)]
pub struct DrawRec {
    pub color: [f32; 4],
    pub m0: [f32; 4],
    pub m1: [f32; 4],
    pub p: [f32; 4],
    pub k: [u32; 4],
    pub c: [u32; 4],
}

/// The frame's data, as the shaders read it.
#[derive(Default)]
pub struct Data {
    pub segs: Vec<[f32; 4]>,
    pub cells: Vec<CellRec>,
    pub insts: Vec<Inst>,
    pub draws: Vec<DrawRec>,
    pub words: Vec<u32>,
    /// Working space for `cells::bin`, kept with the data so it is reused from shape to shape.
    pub scratch: Scratch,
    pub contours: crate::flatten::Polys,
    pub outlines: crate::flatten::Polys,
    pub polygon: crate::flatten::Poly,
}

impl Data {
    /// Shared layout for direct fills and lighting a cached groove texture.
    pub fn vinyl_params(&mut self, v: &overlay_draw::VinylMaterial) {
        let (l, g) = (v.light_color, v.gloss_at);
        self.words_f(&[v.radius, v.platter_radius, l[0], l[1], l[2], v.ambient, v.intensity]);
        self.words.push(v.picture as u32);
        self.words_f(&[g[0], g[1], v.gloss, v.half[0], v.half[1], v.half_dir[0], v.half_dir[1], v.light_dir[0], v.light_dir[1]]);
    }

    fn clear(&mut self) {
        self.segs.clear();
        self.cells.clear();
        self.insts.clear();
        self.draws.clear();
        self.words.clear();
    }

    pub fn words_f(&mut self, vs: &[f32]) {
        self.words.extend(vs.iter().map(|v| v.to_bits()));
    }
}

/// A texture as a pass reads it.
#[derive(Clone)]
pub struct Sampled {
    pub tex: Rc<Texture>,
    pub sampler: SamplerKind,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MeshDraw {
    /// General shader with alpha blending, also used for pixel references.
    Standard,
    /// Establish nearest depth before blending a faded solid.
    Faded,
    /// Skip blending and fragment discard for runs without acrylic.
    OpaqueRuns,
}

pub enum Cmd {
    /// Instanced cell quads `first..first + count`.
    Fill { blend: FillBlend, tex: Option<Sampled>, first: u32, count: u32, scissor: [i32; 4] },
    /// One direction of a blur from `src` (its top-left where the target's is).
    Blur { src: Rc<Texture>, words: u32, dir: u32 },
    /// A dream pressing's shader over the whole target, sampling the record's raster; its parameters are
    /// at `words` (see `canvas::dream`).
    Dream { style: u32, src: Rc<Texture>, words: u32 },
    /// A scene layer's quad; its transform and the rest are at `words`.
    Composite { vinyl: bool, tex: Rc<Texture>, words: u32, mesh: Option<Rc<crate::mesh::Mesh>>, mode: MeshDraw, clip: Option<IRect> },
    /// The finished picture to 8 bits.
    Resolve { src: Rc<Texture>, dither: bool },
}

pub struct Pass {
    /// A cropped scene still projects into the original window-sized viewport.
    pub crop: Option<(vk::Rect2D, vk::Extent2D)>,
    pub depth: Option<Rc<Texture>>,
    pub multisample: Option<Rc<Texture>>,
    pub target: Rc<Texture>,
    /// The target's top-left in device pixels.
    pub origin: (i32, i32),
    pub clear: bool,
    pub cmds: Vec<Cmd>,
}

pub enum Step {
    Pass(Pass),
    /// Builds the texture's mip chain from level 0.
    Mips(Rc<Texture>),
    /// Copies the texture's level 0 into the buffer, row by row, tightly packed.
    Readback(Rc<Texture>, Rc<Buffer>),
    /// Copies pixels from the buffer into the texture's level 0, then builds its mips.
    Upload(Rc<Buffer>, Rc<Texture>),
    /// Leaves the texture for someone outside Vulkan to read (the compositor, through a dmabuf).
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Release(Rc<Texture>),
}

#[derive(Default)]
pub struct Recording {
    pub data: Data,
    pub steps: Vec<Step>,
}

/// How long each array was, so a layer's recording can be taken back when it turns out unchanged.
#[derive(Clone, Copy)]
pub struct Mark {
    segs: usize,
    cells: usize,
    insts: usize,
    draws: usize,
    pub words: usize,
    pub steps: usize,
}

impl Recording {
    pub fn mark(&self) -> Mark {
        let d = &self.data;
        Mark { segs: d.segs.len(), cells: d.cells.len(), insts: d.insts.len(), draws: d.draws.len(), words: d.words.len(), steps: self.steps.len() }
    }

    pub fn rewind(&mut self, m: Mark) {
        let d = &mut self.data;
        d.segs.truncate(m.segs);
        d.cells.truncate(m.cells);
        d.insts.truncate(m.insts);
        d.draws.truncate(m.draws);
        d.words.truncate(m.words);
        self.steps.truncate(m.steps);
    }

    /// The pass drawing into `target`, continuing the last step when it already is one.
    pub fn pass(&mut self, target: &Rc<Texture>, origin: (i32, i32)) -> &mut Pass {
        let reuse = matches!(self.steps.last(), Some(Step::Pass(p)) if Rc::ptr_eq(&p.target, target));
        if !reuse {
            self.steps.push(Step::Pass(Pass { crop: None, depth: None, multisample: None, target: target.clone(), origin, clear: false, cmds: Vec::new() }));
        }
        match self.steps.last_mut() {
            Some(Step::Pass(p)) => p,
            _ => unreachable!(),
        }
    }

    /// Starts `target` over: transparent, then whatever is drawn next.
    pub fn clear(&mut self, target: &Rc<Texture>, origin: (i32, i32)) {
        self.steps.push(Step::Pass(Pass { crop: None, depth: None, multisample: None, target: target.clone(), origin, clear: true, cmds: Vec::new() }));
    }

    /// Finishes `src` into the 8-bit image `out`, dithered or not.
    pub fn resolve(&mut self, src: Rc<Texture>, out: &Rc<Texture>, dither: bool) -> &mut Pass {
        self.clear(out, (0, 0));
        let pass = self.pass(out, (0, 0));
        pass.cmds.push(Cmd::Resolve { src, dither });
        pass
    }

    pub fn read_back(&mut self, gpu: &Rc<Gpu>, src: Rc<Texture>) -> Result<Readback, String> {
        let dst = Readback::new(gpu, src.width, src.height)?;
        dst.record(self, src, false);
        Ok(dst)
    }
}

/// A resolved RGBA8 image and, on devices without host transfers, its staging buffer.
#[derive(Clone)]
pub struct Readback {
    out: Rc<Texture>,
    staging: Option<Rc<Buffer>>,
}

impl Readback {
    pub fn new(gpu: &Rc<Gpu>, w: u32, h: u32) -> Result<Self, String> {
        let out = Texture::new(gpu, w, h, Kind::Output, false)?;
        let staging = if gpu.host_copy.is_some() { None } else { Some(Self::buffer(&out)?) };
        Ok(Self { out, staging })
    }

    fn buffer(out: &Texture) -> Result<Rc<Buffer>, String> {
        Ok(Rc::new(Buffer::new(&out.gpu, u64::from(out.width) * u64::from(out.height) * 4, vk::BufferUsageFlags::TRANSFER_DST)?))
    }

    pub fn record(&self, rec: &mut Recording, src: Rc<Texture>, dither: bool) {
        rec.resolve(src, &self.out, dither);
        if let Some(buf) = &self.staging {
            rec.steps.push(Step::Readback(self.out.clone(), buf.clone()));
        }
    }

    /// Only after the submission fence. If a driver rejects the host copy,
    /// retry the same resolved pixels through the ordinary transfer commands.
    pub fn image(&self, enc: &mut Encoder) -> Result<overlay_draw::Image, String> {
        let (w, h) = (self.out.width, self.out.height);
        if let Some(buf) = &self.staging {
            return Ok(buf.image(w, h));
        }
        if let Some(px) = self.out.host_read() {
            return Ok(overlay_draw::Image::from_premultiplied(w, h, px));
        }
        let buf = Self::buffer(&self.out)?;
        let mut rec = enc.recording();
        rec.steps.push(Step::Readback(self.out.clone(), buf.clone()));
        enc.run(rec)?;
        Ok(buf.image(w, h))
    }
}

/// The GPU side of a frame: its buffers, command buffer and fence, kept from frame to frame.
pub struct Encoder {
    gpu: Rc<Gpu>,
    pipes: Rc<Pipes>,
    pool: vk::CommandPool,
    cb: vk::CommandBuffer,
    fence: vk::Fence,
    #[cfg(target_os = "macos")]
    waiter: Option<FenceWaiter>,
    set: vk::DescriptorSet,
    buffers: [Option<Buffer>; 5],
    /// Bound to set 1 for fills that sample nothing (every pipeline declares the set).
    dummy: Rc<Texture>,
    /// The submission the GPU may still be running: its steps hold every texture and buffer it uses.
    in_flight: Option<Vec<Step>>,
    /// The last recording's arrays, emptied, for the next one to fill without growing them again.
    spare: Data,
}

const STORAGE: vk::BufferUsageFlags = vk::BufferUsageFlags::STORAGE_BUFFER;

impl Encoder {
    pub fn new(gpu: &Rc<Gpu>, pipes: &Rc<Pipes>) -> Result<Encoder, String> {
        unsafe {
            let d = &gpu.device;
            let pool = d
                .create_command_pool(
                    &vk::CommandPoolCreateInfo::default().queue_family_index(gpu.family).flags(vk::CommandPoolCreateFlags::RESET_COMMAND_BUFFER),
                    None,
                )
                .map_err(|e| e.to_string())?;
            let cb = d
                .allocate_command_buffers(&vk::CommandBufferAllocateInfo::default().command_pool(pool).command_buffer_count(1))
                .map_err(|e| e.to_string())?[0];
            let fence = d.create_fence(&vk::FenceCreateInfo::default(), None).map_err(|e| e.to_string())?;
            let layouts = [gpu.set0_layout];
            let set = d
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(gpu.pool).set_layouts(&layouts))
                .map_err(|e| e.to_string())?[0];
            let dummy = Texture::new(gpu, 1, 1, Kind::Target, false)?;
            Ok(Encoder { gpu: gpu.clone(), pipes: pipes.clone(), pool, cb, fence,
                #[cfg(target_os = "macos")]
                waiter: None,
                set, buffers: [None, None, None, None, None], dummy, in_flight: None, spare: Data::default() })
        }
    }

    /// A recording to fill, with the arrays of the last one to reuse.
    pub fn recording(&mut self) -> Recording {
        Recording { data: std::mem::take(&mut self.spare), steps: Vec::new() }
    }

    /// Takes back the arrays of a recording that won't run.
    pub fn recycle(&mut self, mut data: Data) {
        data.clear();
        self.spare = data;
    }

    /// Uploads the data, encodes the steps, submits, and waits for the GPU to finish.
    pub fn run(&mut self, rec: Recording) -> Result<(), String> {
        self.submit(rec)?;
        self.finish(true).map(|_| ())
    }

    /// Whether a submission may still be running.
    pub fn in_flight(&self) -> bool {
        self.in_flight.is_some()
    }

    /// Uploads the data, encodes the steps and submits them, without waiting: `finish` says when the GPU is
    /// done. The buffers and command buffer are shared, so whatever was in flight is finished first.
    pub fn submit(&mut self, rec: Recording) -> Result<(), String> {
        self.finish(true)?;
        let Recording { data, steps } = rec;
        if steps.is_empty() {
            self.recycle(data);
            return Ok(());
        }
        let uploaded = self.upload(&data);
        self.recycle(data);
        uploaded?;
        unsafe {
            let d = &self.gpu.device;
            d.reset_command_buffer(self.cb, vk::CommandBufferResetFlags::empty()).map_err(|e| e.to_string())?;
            d.begin_command_buffer(self.cb, &vk::CommandBufferBeginInfo::default().flags(vk::CommandBufferUsageFlags::ONE_TIME_SUBMIT))
                .map_err(|e| e.to_string())?;
            if self.dummy.layout.get() != vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL {
                self.transition(&self.dummy, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, true);
            }
            for step in &steps {
                self.encode(step);
            }
            d.end_command_buffer(self.cb).map_err(|e| e.to_string())?;
            let cbs = [self.cb];
            let submit = vk::SubmitInfo::default().command_buffers(&cbs);
            d.queue_submit(self.gpu.queue, &[submit], self.fence).map_err(|e| format!("submit: {e}"))?;
        }
        self.in_flight = Some(steps);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    pub fn notify(&mut self, wake: fn()) -> bool {
        if !self.in_flight() {
            return false;
        }
        if self.waiter.is_none() {
            self.waiter = FenceWaiter::new(self.gpu.device.clone(), self.fence, self.gpu.patience);
        }
        let Some(w) = &mut self.waiter else { return false };
        if !w.pending {
            w.pending = w.start.send(wake).is_ok();
        }
        w.pending
    }

    /// Whether the last submission is done (true when there is none), waiting for it when `wait` is set.
    /// Once done, its steps (and the textures they held) are let go, and descriptor sets retired meanwhile
    /// are freed.
    pub fn finish(&mut self, wait: bool) -> Result<bool, String> {
        if self.in_flight.is_none() {
            return Ok(true);
        }
        let d = &self.gpu.device;
        // Never reset the fence while another thread is inside vkWaitForFences.
        #[cfg(target_os = "macos")]
        if let Some(w) = self.waiter.as_mut().filter(|w| w.pending) {
            let result = if wait {
                w.done.recv().ok()
            } else {
                match w.done.try_recv() {
                    Err(std::sync::mpsc::TryRecvError::Empty) => return Ok(false),
                    r => r.ok(),
                }
            };
            w.pending = false;
            if result != Some(Ok(())) {
                return Err(format!("GPU fence wait failed: {result:?}"));
            }
            // The worker has already waited for this fence. The encoder is
            // its only resetter, so the notification is sufficient.
            return self.retire_submission().map(|()| true);
        }
        let done = unsafe {
            if wait {
                let waited = d.wait_for_fences(&[self.fence], true, self.gpu.patience);
                if waited.is_err() {
                    // Hung or lost: nothing may be reset or freed while the GPU could still be using it.
                    let _ = d.device_wait_idle();
                }
                waited.map(|_| true)
            } else {
                d.get_fence_status(self.fence)
            }
        };
        let done = match done {
            Ok(false) => return Ok(false),
            Ok(true) => Ok(()),
            Err(e) => Err(format!("frame fence: {e}")),
        };
        self.retire_submission()?;
        done.map(|_| true)
    }

    fn retire_submission(&mut self) -> Result<(), String> {
        unsafe { self.gpu.device.reset_fences(&[self.fence]).map_err(|e| e.to_string())? };
        self.in_flight = None;
        self.gpu.free_retired_sets();
        Ok(())
    }

    fn upload(&mut self, data: &Data) -> Result<(), String> {
        let parts: [&[u8]; 5] = [
            bytemuck::cast_slice(&data.segs),
            bytemuck::cast_slice(&data.cells),
            bytemuck::cast_slice(&data.insts),
            bytemuck::cast_slice(&data.draws),
            bytemuck::cast_slice(&data.words),
        ];
        let mut changed = false;
        for (i, bytes) in parts.iter().enumerate() {
            let need = (bytes.len() as u64).max(64);
            if self.buffers[i].as_ref().is_none_or(|b| b.size < need) {
                // Room to grow, so a slightly busier frame doesn't make new buffers.
                self.buffers[i] = Some(Buffer::new(&self.gpu, need.next_power_of_two().max(4096), STORAGE)?);
                changed = true;
            }
            self.buffers[i].as_ref().unwrap().write(0, bytes);
        }
        if changed {
            let infos: Vec<[vk::DescriptorBufferInfo; 1]> = self
                .buffers
                .iter()
                .map(|b| [vk::DescriptorBufferInfo::default().buffer(b.as_ref().unwrap().buf).offset(0).range(vk::WHOLE_SIZE)])
                .collect();
            let writes: Vec<_> = infos
                .iter()
                .enumerate()
                .map(|(i, info)| {
                    vk::WriteDescriptorSet::default()
                        .dst_set(self.set)
                        .dst_binding(i as u32)
                        .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                        .buffer_info(info)
                })
                .collect();
            unsafe { self.gpu.device.update_descriptor_sets(&writes, &[]) };
        }
        Ok(())
    }

    /// Moves every mip level of `tex` to `layout`. Barriers are broad: a frame has a few dozen of them
    /// at most, and getting one too narrow is a bug that only some drivers show.
    unsafe fn transition(&self, tex: &Texture, layout: vk::ImageLayout, discard: bool) {
        let old = if discard { vk::ImageLayout::UNDEFINED } else { tex.layout.get() };
        if old == layout && layout != vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL {
            return;
        }
        self.barrier(tex, old, layout, 0, tex.mips, vk::QUEUE_FAMILY_IGNORED);
        tex.layout.set(layout);
    }

    unsafe fn barrier(&self, tex: &Texture, old: vk::ImageLayout, new: vk::ImageLayout, base: u32, count: u32, dst_family: u32) {
        let b = vk::ImageMemoryBarrier::default()
            .src_access_mask(vk::AccessFlags::MEMORY_WRITE)
            .dst_access_mask(vk::AccessFlags::MEMORY_READ | vk::AccessFlags::MEMORY_WRITE)
            .old_layout(old)
            .new_layout(new)
            .src_queue_family_index(if dst_family == vk::QUEUE_FAMILY_IGNORED { vk::QUEUE_FAMILY_IGNORED } else { self.gpu.family })
            .dst_queue_family_index(dst_family)
            .image(tex.image)
            .subresource_range(if tex.format == self.gpu.depth_format { range(base, count).aspect_mask(vk::ImageAspectFlags::DEPTH) } else { range(base, count) });
        self.gpu.device.cmd_pipeline_barrier(
            self.cb,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::PipelineStageFlags::ALL_COMMANDS,
            vk::DependencyFlags::empty(),
            &[],
            &[],
            &[b],
        );
    }

    unsafe fn encode(&self, step: &Step) {
        let pipes = &self.pipes;
        let d = &self.gpu.device;
        let cb = self.cb;
        match step {
            Step::Pass(p) => {
                for c in &p.cmds {
                    let src = match c {
                        Cmd::Fill { tex: Some(s), .. } => Some(&s.tex),
                        Cmd::Blur { src, .. } | Cmd::Composite { tex: src, .. } | Cmd::Resolve { src, .. } | Cmd::Dream { src, .. } => Some(src),
                        Cmd::Fill { tex: None, .. } => None,
                    };
                    if let Some(t) = src {
                        self.transition(t, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, false);
                    }
                }
                let t = &p.target;
                self.transition(t, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, p.clear);
                // A smaller scene leaves transparent margins in a full-size readback.
                // Clear them on load and restrict texelFetch to the source extent.
                let load = if matches!(p.cmds.first(), Some(Cmd::Resolve { src, .. }) if src.width >= t.width && src.height >= t.height) {
                    vk::AttachmentLoadOp::DONT_CARE
                } else if p.clear {
                    vk::AttachmentLoadOp::CLEAR
                } else {
                    vk::AttachmentLoadOp::LOAD
                };
                let mut attach = [vk::RenderingAttachmentInfo::default()
                    .image_view(t.attach_view())
                    .image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL)
                    .load_op(load)
                    .store_op(vk::AttachmentStoreOp::STORE)
                    .clear_value(vk::ClearValue { color: vk::ClearColorValue { float32: [0.0; 4] } })];
                if let Some(color) = &p.multisample {
                    self.transition(color, vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL, true);
                    attach[0] = attach[0].image_view(color.view)
                        .store_op(vk::AttachmentStoreOp::DONT_CARE)
                        .resolve_mode(vk::ResolveModeFlags::AVERAGE)
                        .resolve_image_view(t.attach_view())
                        .resolve_image_layout(vk::ImageLayout::COLOR_ATTACHMENT_OPTIMAL);
                }
                let (area, viewport) = p.crop.unwrap_or((vk::Rect2D {
                    offset: vk::Offset2D { x: 0, y: 0 },
                    extent: vk::Extent2D { width: t.width, height: t.height },
                }, vk::Extent2D { width: t.width, height: t.height }));
                // A view of level 0 only: targets with mips are drawn at full size and their mips built after.
                let mut info = vk::RenderingInfo::default().render_area(area).layer_count(1).color_attachments(&attach);
                let depth;
                if let Some(z) = &p.depth {
                    let layout = vk::ImageLayout::DEPTH_STENCIL_ATTACHMENT_OPTIMAL;
                    self.transition(z, layout, true);
                    depth = vk::RenderingAttachmentInfo::default()
                        .image_view(z.view)
                        .image_layout(layout)
                        .load_op(vk::AttachmentLoadOp::CLEAR)
                        .store_op(vk::AttachmentStoreOp::DONT_CARE)
                        .clear_value(vk::ClearValue { depth_stencil: vk::ClearDepthStencilValue { depth: 1.0, stencil: 0 } });
                    info = info.depth_attachment(&depth);
                }
                self.gpu.begin_rendering(cb, &info);
                let vp = vk::Viewport { x: 0.0, y: 0.0, width: viewport.width as f32, height: viewport.height as f32, min_depth: 0.0, max_depth: 1.0 };
                d.cmd_set_viewport(cb, 0, &[vp]);
                let mut last_scissor = None;
                d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.gpu.pipeline_layout, 0, &[self.set], &[]);
                let mut bound = (vk::Pipeline::null(), vk::DescriptorSet::null());
                let dummy = self.dummy.set(SamplerKind::Clamp);
                for c in &p.cmds {
                    // Push constants: the target's origin and size, then the command's own four words.
                    let mut push = [p.origin.0 as u32, p.origin.1 as u32, (viewport.width as f32).to_bits(), (viewport.height as f32).to_bits(), 0, 0, 0, 0];
                    let mut scissor = area;
                    // What to draw: pipeline, texture set, vertices, instances, first instance.
                    let (pipe, set, verts, count, first) = match c {
                        Cmd::Fill { blend, tex, first, count, scissor: s } => {
                            let (x0, y0) = ((s[0] - p.origin.0).max(0), (s[1] - p.origin.1).max(0));
                            let (x1, y1) = ((s[2] - p.origin.0).min(t.width as i32), (s[3] - p.origin.1).min(t.height as i32));
                            if x1 <= x0 || y1 <= y0 || *count == 0 {
                                continue;
                            }
                            scissor = vk::Rect2D {
                                offset: vk::Offset2D { x: x0, y: y0 },
                                extent: vk::Extent2D { width: (x1 - x0) as u32, height: (y1 - y0) as u32 },
                            };
                            let pipe = if t.format == vk::Format::R16G16_SFLOAT {
                                debug_assert!(*blend == FillBlend::Normal && tex.is_none());
                                pipes.ink
                            } else if t.format == vk::Format::R16_SFLOAT {
                                debug_assert!(*blend == FillBlend::Normal && tex.is_none());
                                pipes.mask_fill
                            } else {
                                pipes.fill(*blend)
                            };
                            (pipe, tex.as_ref().map_or(dummy, |s| s.tex.set(s.sampler)), 6, *count, *first)
                        }
                        Cmd::Blur { src, words, dir } => {
                            push[4..8].copy_from_slice(&[*words, *dir, (src.width as f32).to_bits(), (src.height as f32).to_bits()]);
                            let pipe = if t.format == vk::Format::R16_SFLOAT { pipes.mask_blur } else { pipes.blur };
                            (pipe, src.set(SamplerKind::Border), 3, 1, 0)
                        }
                        Cmd::Dream { style, src, words } => {
                            let Some(pipe) = pipes.dream(*style as usize) else { continue };
                            push[4] = *words;
                            (pipe, src.set(SamplerKind::Clamp), 3, 1, 0)
                        }
                        Cmd::Composite { vinyl, tex, words, mesh, mode, clip } => {
                            if let Some(rect) = clip {
                                let vk::Offset2D { x, y } = area.offset;
                                let r = rect.intersect(&IRect::new(x, y, x + area.extent.width as i32, y + area.extent.height as i32));
                                if r.is_empty() { continue }
                                scissor.offset = vk::Offset2D { x: r.x0, y: r.y0 };
                                scissor.extent = vk::Extent2D { width: r.width() as u32, height: r.height() as u32 };
                            }
                            push[4] = *words;
                            let pipe = if let Some(m) = mesh {
                                if *mode == MeshDraw::OpaqueRuns && m.runs[0].1 { pipes.opaque } else { pipes.mesh }
                            } else if *vinyl {
                                if p.depth.is_some() { pipes.vinyl_depth } else { pipes.vinyl_flat }
                            } else if tex.format == vk::Format::R16G16_SFLOAT {
                                if p.depth.is_some() { pipes.ink_depth } else { pipes.ink_flat }
                            } else if p.depth.is_some() {
                                pipes.flat_with_depth
                            } else {
                                pipes.composite
                            };
                            (pipe, tex.set(SamplerKind::Layer), 6, 1, 0)
                        }
                        Cmd::Resolve { src, dither } => {
                            scissor.extent.width = t.width.min(src.width);
                            scissor.extent.height = t.height.min(src.height);
                            push[4] = *dither as u32;
                            let resolve = pipes.resolve;
                            #[cfg(target_os = "macos")]
                            let resolve = if t.surface.is_some() { pipes.bgra } else { resolve };
                            (resolve, src.set(SamplerKind::Clamp), 3, 1, 0)
                        }
                    };
                    if pipe != bound.0 {
                        d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe);
                    }
                    if set != bound.1 {
                        d.cmd_bind_descriptor_sets(cb, vk::PipelineBindPoint::GRAPHICS, self.gpu.pipeline_layout, 1, &[set], &[]);
                    }
                    bound = (pipe, set);
                    if last_scissor != Some(scissor) {
                        d.cmd_set_scissor(cb, 0, &[scissor]);
                        last_scissor = Some(scissor);
                    }
                    d.cmd_push_constants(cb, self.gpu.pipeline_layout, vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT, 0, bytemuck::cast_slice(&push));
                    if let Cmd::Composite { mesh: Some(m), mode, .. } = c {
                        d.cmd_bind_vertex_buffers(cb, 0, &[m.buffer.buf], &[0]);
                        d.cmd_bind_index_buffer(cb, m.buffer.buf, m.index_offset, vk::IndexType::UINT16);
                        // Establish the nearest surface before blending a faded solid.
                        // Opaque meshes can overwrite farther faces in a single draw.
                        if *mode == MeshDraw::Faded {
                            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipes.mesh_depth);
                            d.cmd_draw_indexed(cb, m.count, 1, 0, 0, 0);
                            d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipe);
                        }
                        if *mode == MeshDraw::OpaqueRuns {
                            for (range, opaque) in &m.runs {
                                let pipeline = if *opaque { pipes.opaque } else { pipes.mesh };
                                if bound.0 != pipeline {
                                    d.cmd_bind_pipeline(cb, vk::PipelineBindPoint::GRAPHICS, pipeline);
                                    bound.0 = pipeline;
                                }
                                d.cmd_draw_indexed(cb, range.len() as u32, 1, range.start, 0, 0);
                            }
                        } else {
                            d.cmd_draw_indexed(cb, m.count, 1, 0, 0, 0);
                        }
                    } else {
                        d.cmd_draw(cb, verts, count, 0, first);
                    }
                }
                self.gpu.end_rendering(cb);
            }
            Step::Mips(t) => self.mips(t),
            Step::Readback(t, buf) => {
                self.transition(t, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, false);
                d.cmd_copy_image_to_buffer(cb, t.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, buf.buf, &[copy_region(t)]);
                let b = vk::BufferMemoryBarrier::default()
                    .src_access_mask(vk::AccessFlags::TRANSFER_WRITE)
                    .dst_access_mask(vk::AccessFlags::HOST_READ)
                    .src_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .dst_queue_family_index(vk::QUEUE_FAMILY_IGNORED)
                    .buffer(buf.buf)
                    .size(vk::WHOLE_SIZE);
                d.cmd_pipeline_barrier(cb, vk::PipelineStageFlags::TRANSFER, vk::PipelineStageFlags::HOST, vk::DependencyFlags::empty(), &[], &[b], &[]);
            }
            Step::Upload(buf, t) => {
                self.transition(t, vk::ImageLayout::TRANSFER_DST_OPTIMAL, true);
                d.cmd_copy_buffer_to_image(cb, buf.buf, t.image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[copy_region(t)]);
                self.mips(t);
            }
            Step::Release(t) => {
                // Handed to another queue family (the system's): finished, in a layout anyone can read.
                let old = t.layout.get();
                let family = if self.gpu.foreign_queue { vk::QUEUE_FAMILY_FOREIGN_EXT } else { vk::QUEUE_FAMILY_EXTERNAL };
                self.barrier(t, old, vk::ImageLayout::GENERAL, 0, t.mips, family);
                t.layout.set(vk::ImageLayout::UNDEFINED);
            }
        }
    }

    /// Halves level after level with linear filtering, then leaves every level ready to sample.
    unsafe fn mips(&self, t: &Texture) {
        let d = &self.gpu.device;
        if t.mips <= 1 {
            self.transition(t, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, false);
            return;
        }
        let old = t.layout.get();
        self.barrier(t, old, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, 0, 1, vk::QUEUE_FAMILY_IGNORED);
        self.barrier(t, vk::ImageLayout::UNDEFINED, vk::ImageLayout::TRANSFER_DST_OPTIMAL, 1, t.mips - 1, vk::QUEUE_FAMILY_IGNORED);
        let (mut w, mut h) = (t.width as i32, t.height as i32);
        for level in 1..t.mips {
            let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
            let sub = |l: u32| vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(l).layer_count(1);
            let blit = vk::ImageBlit::default()
                .src_subresource(sub(level - 1))
                .src_offsets([vk::Offset3D { x: 0, y: 0, z: 0 }, vk::Offset3D { x: w, y: h, z: 1 }])
                .dst_subresource(sub(level))
                .dst_offsets([vk::Offset3D { x: 0, y: 0, z: 0 }, vk::Offset3D { x: nw, y: nh, z: 1 }]);
            d.cmd_blit_image(self.cb, t.image, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, t.image, vk::ImageLayout::TRANSFER_DST_OPTIMAL, &[blit], vk::Filter::LINEAR);
            self.barrier(t, vk::ImageLayout::TRANSFER_DST_OPTIMAL, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, level, 1, vk::QUEUE_FAMILY_IGNORED);
            (w, h) = (nw, nh);
        }
        self.barrier(t, vk::ImageLayout::TRANSFER_SRC_OPTIMAL, vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL, 0, t.mips, vk::QUEUE_FAMILY_IGNORED);
        t.layout.set(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL);
    }
}

/// A copy of the texture's level 0 to or from tightly packed rows in a buffer.
fn copy_region(t: &Texture) -> vk::BufferImageCopy {
    vk::BufferImageCopy::default()
        .image_subresource(vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(0).layer_count(1))
        .image_extent(vk::Extent3D { width: t.width, height: t.height, depth: 1 })
}

/// Only the fence and device handles cross threads. The encoder retains the device
/// and joins this worker before destroying either handle, including on device loss.
#[cfg(target_os = "macos")]
struct FenceWaiter {
    start: std::sync::mpsc::SyncSender<fn()>,
    done: std::sync::mpsc::Receiver<Result<(), vk::Result>>,
    worker: std::thread::JoinHandle<()>,
    pending: bool,
}

#[cfg(target_os = "macos")]
impl FenceWaiter {
    fn new(device: ash::Device, fence: vk::Fence, timeout: u64) -> Option<Self> {
        let (start, jobs) = std::sync::mpsc::sync_channel::<fn()>(1);
        let (finish, done) = std::sync::mpsc::sync_channel(1);
        let worker = std::thread::Builder::new().name("Overlay fence".into()).spawn(move || {
            while let Ok(wake) = jobs.recv() {
                // SAFETY: finish consumes the result before resetting the fence.
                let result = unsafe { device.wait_for_fences(&[fence], true, timeout) };
                if finish.send(result).is_err() {
                    break;
                }
                wake();
            }
        }).ok()?;
        Some(Self { start, done, worker, pending: false })
    }
}

impl Drop for Encoder {
    fn drop(&mut self) {
        #[cfg(target_os = "macos")]
        if let Some(w) = self.waiter.take() {
            drop(w.start);
            let _ = w.worker.join();
        }
        unsafe {
            let d = &self.gpu.device;
            let _ = d.device_wait_idle();
            let _ = d.free_descriptor_sets(self.gpu.pool, &[self.set]);
            d.destroy_fence(self.fence, None);
            d.destroy_command_pool(self.pool, None);
        }
    }
}
