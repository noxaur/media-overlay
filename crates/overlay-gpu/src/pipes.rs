//! The pipelines: fills under each blend mode the GPU does in fixed function, blurs, the compositor's
//! layer quads, the 8-bit resolve, and the dream pressings. All draw without vertex buffers; everything
//! comes from set 0.

use std::cell::RefCell;
use std::rc::Rc;

use ash::vk;

use crate::device::Gpu;

macro_rules! spv {
    ($name:literal) => {
        include_bytes!(concat!(env!("OUT_DIR"), "/", $name))
    };
}

// `DREAMS`: each dream pressing's fragment shader, in the order of overlay-draw's `scene::dream::STYLES`.
include!(concat!(env!("OUT_DIR"), "/dreams.rs"));

/// How a fill lands on what is underneath (all premultiplied).
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum FillBlend {
    /// Source over.
    Normal,
    /// s + d − s·d.
    Screen,
    /// s + d.
    Plus,
    /// d·(1 − sa).
    DestOut,
    /// s·da + d·(1 − sa).
    SourceAtop,
    /// d·sa (the shader writes the factor; see `fill.frag`).
    DestIn,
    /// Dual source: s·(1 − da) + d·(s + 1 − sa); alpha as source over.
    Multiply,
    /// Dual source: s·cov + d·(1 − cov).
    Copy,
}

impl FillBlend {
    pub const ALL: [FillBlend; 8] = [
        FillBlend::Normal,
        FillBlend::Screen,
        FillBlend::Plus,
        FillBlend::DestOut,
        FillBlend::SourceAtop,
        FillBlend::DestIn,
        FillBlend::Multiply,
        FillBlend::Copy,
    ];

    fn dual(self) -> bool {
        matches!(self, FillBlend::Multiply | FillBlend::Copy)
    }

    /// The `B_*` constant the fill shader switches on.
    pub fn shader_mode(self) -> u32 {
        match self {
            FillBlend::Multiply => 1,
            FillBlend::Copy => 2,
            FillBlend::DestIn => 3,
            _ => 0,
        }
    }

    fn state(self) -> vk::PipelineColorBlendAttachmentState {
        use vk::BlendFactor as F;
        let (src, dst, src_a, dst_a) = match self {
            FillBlend::Normal => (F::ONE, F::ONE_MINUS_SRC_ALPHA, F::ONE, F::ONE_MINUS_SRC_ALPHA),
            FillBlend::Screen => (F::ONE, F::ONE_MINUS_SRC_COLOR, F::ONE, F::ONE_MINUS_SRC_ALPHA),
            FillBlend::Plus => (F::ONE, F::ONE, F::ONE, F::ONE),
            FillBlend::DestOut => (F::ZERO, F::ONE_MINUS_SRC_ALPHA, F::ZERO, F::ONE_MINUS_SRC_ALPHA),
            FillBlend::SourceAtop => (F::DST_ALPHA, F::ONE_MINUS_SRC_ALPHA, F::DST_ALPHA, F::ONE_MINUS_SRC_ALPHA),
            FillBlend::DestIn => (F::ZERO, F::SRC_ALPHA, F::ZERO, F::SRC_ALPHA),
            FillBlend::Multiply => (F::ONE_MINUS_DST_ALPHA, F::SRC1_COLOR, F::ONE, F::ONE_MINUS_SRC_ALPHA),
            FillBlend::Copy => (F::ONE, F::SRC1_COLOR, F::ONE, F::SRC1_ALPHA),
        };
        vk::PipelineColorBlendAttachmentState::default()
            .blend_enable(true)
            .src_color_blend_factor(src)
            .dst_color_blend_factor(dst)
            .color_blend_op(vk::BlendOp::ADD)
            .src_alpha_blend_factor(src_a)
            .dst_alpha_blend_factor(dst_a)
            .alpha_blend_op(vk::BlendOp::ADD)
            .color_write_mask(vk::ColorComponentFlags::RGBA)
    }
}

pub struct Pipes {
    gpu: Rc<Gpu>,
    fills: Vec<(FillBlend, vk::Pipeline)>,
    pub blur: vk::Pipeline,
    pub composite: vk::Pipeline,
    pub resolve: vk::Pipeline,
    modules: Vec<vk::ShaderModule>,
    full_v: vk::ShaderModule,
    /// Made the first time each is drawn: most frames show none, and none shows more than a couple.
    dreams: RefCell<Vec<Option<vk::Pipeline>>>,
}

impl Pipes {
    pub fn new(gpu: &Rc<Gpu>) -> Result<Pipes, String> {
        let mut p = Pipes {
            gpu: gpu.clone(),
            fills: Vec::new(),
            blur: vk::Pipeline::null(),
            composite: vk::Pipeline::null(),
            resolve: vk::Pipeline::null(),
            modules: Vec::new(),
            full_v: vk::ShaderModule::null(),
            dreams: RefCell::new(vec![None; DREAMS.len()]),
        };
        let fill_v = p.module(spv!("fill.vert.spv"))?;
        let fill_f = p.module(spv!("fill.frag.spv"))?;
        let fill_dual = if gpu.dual_source { Some(p.module(spv!("fill_dual.frag.spv"))?) } else { None };
        let full_v = p.module(spv!("full.vert.spv"))?;
        let blur_f = p.module(spv!("blur.frag.spv"))?;
        let comp_v = p.module(spv!("composite.vert.spv"))?;
        let comp_f = p.module(spv!("composite.frag.spv"))?;
        let resolve_f = p.module(spv!("resolve.frag.spv"))?;
        let target = vk::Format::R16G16B16A16_SFLOAT;
        for b in FillBlend::ALL {
            let frag = if b.dual() {
                match fill_dual {
                    Some(f) => f,
                    // Without dual-source blending these two fall back to source over (see `canvas::fill_blend`).
                    None => continue,
                }
            } else {
                fill_f
            };
            let pipe = p.pipeline(fill_v, frag, target, Some(b.state()))?;
            p.fills.push((b, pipe));
        }
        let over = FillBlend::Normal.state();
        p.blur = p.pipeline(full_v, blur_f, target, None)?;
        p.composite = p.pipeline(comp_v, comp_f, target, Some(over))?;
        p.resolve = p.pipeline(full_v, resolve_f, vk::Format::R8G8B8A8_UNORM, None)?;
        p.full_v = full_v;
        Ok(p)
    }

    /// The pipeline for dream pressing `style` (overlay-draw's `scene::dream::STYLES` index), made on first
    /// use; None when there is no such style or it would not build.
    pub fn dream(&self, style: usize) -> Option<vk::Pipeline> {
        if let Some(p) = self.dreams.borrow().get(style).copied().flatten() {
            return Some(p);
        }
        let bytes = DREAMS.get(style)?;
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let module = unsafe { self.gpu.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }.ok()?;
        let pipe = self.pipeline(self.full_v, module, vk::Format::R16G16B16A16_SFLOAT, None);
        unsafe { self.gpu.device.destroy_shader_module(module, None) };
        let pipe = pipe.map_err(|e| eprintln!("overlay-gpu: dream pressing {style}: {e}")).ok()?;
        self.dreams.borrow_mut()[style] = Some(pipe);
        Some(pipe)
    }

    pub fn fill(&self, b: FillBlend) -> vk::Pipeline {
        self.fills.iter().find(|(k, _)| *k == b).or_else(|| self.fills.first()).map(|(_, p)| *p).unwrap()
    }

    pub fn has(&self, b: FillBlend) -> bool {
        self.fills.iter().any(|(k, _)| *k == b)
    }

    fn module(&mut self, bytes: &[u8]) -> Result<vk::ShaderModule, String> {
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        let m = unsafe { self.gpu.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }
            .map_err(|e| format!("shader module: {e}"))?;
        self.modules.push(m);
        Ok(m)
    }

    fn pipeline(
        &self,
        vert: vk::ShaderModule,
        frag: vk::ShaderModule,
        format: vk::Format,
        blend: Option<vk::PipelineColorBlendAttachmentState>,
    ) -> Result<vk::Pipeline, String> {
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let vertex = vk::PipelineVertexInputStateCreateInfo::default();
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(vk::SampleCountFlags::TYPE_1);
        let attach = [blend.unwrap_or(
            vk::PipelineColorBlendAttachmentState::default().blend_enable(false).color_write_mask(vk::ColorComponentFlags::RGBA),
        )];
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attach);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dyn_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let formats = [format];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        let info = vk::GraphicsPipelineCreateInfo::default()
            .stages(&stages)
            .vertex_input_state(&vertex)
            .input_assembly_state(&assembly)
            .viewport_state(&viewport)
            .rasterization_state(&raster)
            .multisample_state(&ms)
            .color_blend_state(&cb)
            .dynamic_state(&dyn_state)
            .layout(self.gpu.pipeline_layout)
            .push_next(&mut rendering);
        unsafe {
            self.gpu
                .device
                .create_graphics_pipelines(vk::PipelineCache::null(), &[info], None)
                .map(|v| v[0])
                .map_err(|(_, e)| format!("pipeline: {e}"))
        }
    }
}

impl Drop for Pipes {
    fn drop(&mut self) {
        unsafe {
            let d = &self.gpu.device;
            let _ = d.device_wait_idle();
            for (_, p) in &self.fills {
                d.destroy_pipeline(*p, None);
            }
            for p in [self.blur, self.composite, self.resolve] {
                d.destroy_pipeline(p, None);
            }
            for p in self.dreams.borrow().iter().flatten() {
                d.destroy_pipeline(*p, None);
            }
            for m in &self.modules {
                d.destroy_shader_module(*m, None);
            }
        }
    }
}
