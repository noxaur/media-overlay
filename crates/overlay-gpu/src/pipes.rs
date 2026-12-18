//! The pipelines: fills under each blend mode the GPU does in fixed function, blurs, the compositor's
//! layer quads, the 8-bit resolve, and the dream pressings. Only indexed solids use vertex buffers.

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

#[derive(Clone, Copy, PartialEq)]
enum Surface {
    Flat,
    Overlay,
    Solid,
    DepthOnly,
}

pub struct Pipes {
    gpu: Rc<Gpu>,
    /// By `FillBlend`; null for the dual-source blends on a GPU without dual-source blending (the canvas
    /// never asks for those, see `canvas::fill_blend`).
    fills: [vk::Pipeline; FillBlend::ALL.len()],
    pub blur: vk::Pipeline,
    pub ink: vk::Pipeline,
    pub ink_flat: vk::Pipeline,
    pub ink_depth: vk::Pipeline,
    pub vinyl_depth: vk::Pipeline,
    pub vinyl_flat: vk::Pipeline,
    pub mask_fill: vk::Pipeline,
    pub mask_blur: vk::Pipeline,
    pub composite: vk::Pipeline,
    pub opaque: vk::Pipeline,
    pub mesh: vk::Pipeline,
    pub mesh_depth: vk::Pipeline,
    pub flat_with_depth: vk::Pipeline,
    pub resolve: vk::Pipeline,
    #[cfg(target_os = "macos")]
    pub bgra: vk::Pipeline,
    /// The vertex shader every dream pressing shares.
    full_v: vk::ShaderModule,
    /// Made the first time each is drawn: most frames show none, and none shows more than a couple.
    dreams: RefCell<Vec<Option<vk::Pipeline>>>,
}

impl Pipes {
    pub fn new(gpu: &Rc<Gpu>) -> Result<Pipes, String> {
        let mut p = Pipes {
            gpu: gpu.clone(),
            fills: [vk::Pipeline::null(); FillBlend::ALL.len()],
            blur: vk::Pipeline::null(),
            ink: vk::Pipeline::null(),
            ink_flat: vk::Pipeline::null(),
            ink_depth: vk::Pipeline::null(),
            vinyl_depth: vk::Pipeline::null(),
            vinyl_flat: vk::Pipeline::null(),
            mask_fill: vk::Pipeline::null(),
            mask_blur: vk::Pipeline::null(),
            composite: vk::Pipeline::null(),
            opaque: vk::Pipeline::null(),
            mesh: vk::Pipeline::null(),
            mesh_depth: vk::Pipeline::null(),
            flat_with_depth: vk::Pipeline::null(),
            resolve: vk::Pipeline::null(),
            #[cfg(target_os = "macos")]
            bgra: vk::Pipeline::null(),
            full_v: vk::ShaderModule::null(),
            dreams: RefCell::new(vec![None; DREAMS.len()]),
        };
        // The modules only matter while the pipelines are made (a failure drops `p`, which cleans up what exists).
        let mut temp = Vec::new();
        let built = p.build(&mut temp);
        for m in temp.into_iter().filter(|m| *m != p.full_v) {
            unsafe { gpu.device.destroy_shader_module(m, None) };
        }
        built.map(|_| p)
    }

    fn build(&mut self, temp: &mut Vec<vk::ShaderModule>) -> Result<(), String> {
        let mut module = |p: &Pipes, bytes: &[u8]| -> Result<vk::ShaderModule, String> {
            let m = p.create_module(bytes)?;
            temp.push(m);
            Ok(m)
        };
        let fill_v = module(self, spv!("fill.vert.spv"))?;
        let fill_f = module(self, spv!("fill.frag.spv"))?;
        let fill_dual = if self.gpu.dual_source { Some(module(self, spv!("fill_dual.frag.spv"))?) } else { None };
        let full_v = module(self, spv!("full.vert.spv"))?;
        // Kept: the dream pipelines are made later and need it then.
        self.full_v = full_v;
        let blur_f = module(self, spv!("blur.frag.spv"))?;
        let comp_v = module(self, spv!("composite.vert.spv"))?;
        let comp_f = module(self, spv!("composite.frag.spv"))?;
        let resolve_f = module(self, spv!("resolve.frag.spv"))?;
        let target = vk::Format::R16G16B16A16_SFLOAT;
        for b in FillBlend::ALL {
            if let Some(frag) = if b.dual() { fill_dual } else { Some(fill_f) } {
                self.fills[b as usize] = self.pipeline(fill_v, frag, target, Some(b.state()))?;
            }
        }
        self.blur = self.pipeline(full_v, blur_f, target, None)?;
        let mask = vk::Format::R16_SFLOAT;
        let features = unsafe { self.gpu.instance.get_physical_device_format_properties(self.gpu.phys, mask) };
        if features.optimal_tiling_features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT
            | vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR)
        {
            // A white mask is painted in one draw onto a cleared target.
            if let Ok(fill) = self.pipeline(fill_v, fill_f, mask, None) {
                if let Ok(blur) = self.pipeline(full_v, blur_f, mask, None) {
                    self.mask_fill = fill;
                    self.mask_blur = blur;
                } else {
                    unsafe { self.gpu.device.destroy_pipeline(fill, None) };
                }
            }
        }
        let ink = vk::Format::R16G16_SFLOAT;
        let required = vk::FormatFeatureFlags::COLOR_ATTACHMENT_BLEND | vk::FormatFeatureFlags::COLOR_ATTACHMENT
            | vk::FormatFeatureFlags::SAMPLED_IMAGE | vk::FormatFeatureFlags::SAMPLED_IMAGE_FILTER_LINEAR
            | vk::FormatFeatureFlags::BLIT_SRC | vk::FormatFeatureFlags::BLIT_DST;
        let props = unsafe { self.gpu.instance.get_physical_device_format_properties(self.gpu.phys, ink) };
        if props.optimal_tiling_features.contains(required) {
            let mut build_ink = || -> Result<(), String> {
                let fill = module(self, spv!("ink.frag.spv"))?;
                let comp = module(self, spv!("ink_composite.frag.spv"))?;
                let blend = Some(FillBlend::Normal.state());
                self.ink_flat = self.pipeline(comp_v, comp, target, blend)?;
                self.ink_depth = self.graphics(comp_v, comp, target, blend, Surface::Overlay)?;
                self.ink = self.pipeline(fill_v, fill, ink, blend)?;
                Ok(())
            };
            if let Err(e) = build_ink() {
                eprintln!("overlay-gpu: using RGBA for outlines ({e})");
            }
        }
        self.composite = self.pipeline(comp_v, comp_f, target, Some(FillBlend::Normal.state()))?;
        let vinyl = module(self, spv!("vinyl_composite.frag.spv"))?;
        self.vinyl_flat = self.pipeline(comp_v, vinyl, target, Some(FillBlend::Normal.state()))?;
        self.vinyl_depth = self.graphics(comp_v, vinyl, target, Some(FillBlend::Normal.state()), Surface::Overlay)?;
        let mesh_v = module(self, spv!("mesh.vert.spv"))?;
        let mesh_f = module(self, spv!("mesh.frag.spv"))?;
        // Keep the exact same fragment math for both pipelines. Compiling out
        // the acrylic branch changes rounding on Apple GPUs, even on solid faces.
        let solid_f = module(self, spv!("solid.frag.spv"))?;
        self.opaque = self.graphics(mesh_v, solid_f, target, None, Surface::Solid)?;
        self.mesh = self.graphics(mesh_v, mesh_f, target, Some(FillBlend::Normal.state()), Surface::Solid)?;
        // A zero write mask leaves only depth writes, including the same fragment discards.
        self.mesh_depth = self.graphics(mesh_v, mesh_f, target, Some(vk::PipelineColorBlendAttachmentState::default()), Surface::DepthOnly)?;
        self.flat_with_depth = self.graphics(comp_v, comp_f, target, Some(FillBlend::Normal.state()), Surface::Overlay)?;
        #[cfg(target_os = "macos")]
        if self.gpu.metal_objects {
            self.bgra = self.pipeline(full_v, resolve_f, vk::Format::B8G8R8A8_UNORM, None)?;
        }
        self.resolve = self.pipeline(full_v, resolve_f, vk::Format::R8G8B8A8_UNORM, None)?;
        Ok(())
    }

    /// The pipeline for dream pressing `style` (overlay-draw's `scene::dream::STYLES` index), made on first
    /// use; None when there is no such style or it would not build.
    pub fn dream(&self, style: usize) -> Option<vk::Pipeline> {
        if let Some(p) = self.dreams.borrow().get(style).copied().flatten() {
            return Some(p);
        }
        let module = self.create_module(DREAMS.get(style)?).ok()?;
        let pipe = self.pipeline(self.full_v, module, vk::Format::R16G16B16A16_SFLOAT, None);
        unsafe { self.gpu.device.destroy_shader_module(module, None) };
        let pipe = pipe.map_err(|e| eprintln!("overlay-gpu: dream pressing {style}: {e}")).ok()?;
        self.dreams.borrow_mut()[style] = Some(pipe);
        Some(pipe)
    }

    pub fn fill(&self, b: FillBlend) -> vk::Pipeline {
        self.fills[b as usize]
    }

    fn create_module(&self, bytes: &[u8]) -> Result<vk::ShaderModule, String> {
        let words: Vec<u32> = bytes.as_chunks::<4>().0.iter().map(|c| u32::from_le_bytes(*c)).collect();
        unsafe { self.gpu.device.create_shader_module(&vk::ShaderModuleCreateInfo::default().code(&words), None) }
            .map_err(|e| format!("shader module: {e}"))
    }

    fn pipeline(
        &self,
        vert: vk::ShaderModule,
        frag: vk::ShaderModule,
        format: vk::Format,
        blend: Option<vk::PipelineColorBlendAttachmentState>,
    ) -> Result<vk::Pipeline, String> {
        self.graphics(vert, frag, format, blend, Surface::Flat)
    }

    fn graphics(
        &self,
        vert: vk::ShaderModule,
        frag: vk::ShaderModule,
        format: vk::Format,
        blend: Option<vk::PipelineColorBlendAttachmentState>,
        surface: Surface,
    ) -> Result<vk::Pipeline, String> {
        let stages = [
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::VERTEX).module(vert).name(c"main"),
            vk::PipelineShaderStageCreateInfo::default().stage(vk::ShaderStageFlags::FRAGMENT).module(frag).name(c"main"),
        ];
        let mut vertex = vk::PipelineVertexInputStateCreateInfo::default();
        let bindings = [vk::VertexInputBindingDescription::default().stride(8)];
        let attributes = [vk::VertexInputAttributeDescription::default().format(vk::Format::R16G16B16A16_SINT)];
        let mesh = matches!(surface, Surface::Solid | Surface::DepthOnly);
        if mesh {
            vertex = vertex.vertex_binding_descriptions(&bindings).vertex_attribute_descriptions(&attributes);
        }
        let z = vk::PipelineDepthStencilStateCreateInfo::default()
            .depth_test_enable(mesh).depth_write_enable(mesh).depth_compare_op(vk::CompareOp::LESS_OR_EQUAL);
        let assembly = vk::PipelineInputAssemblyStateCreateInfo::default().topology(vk::PrimitiveTopology::TRIANGLE_LIST);
        let viewport = vk::PipelineViewportStateCreateInfo::default().viewport_count(1).scissor_count(1);
        let raster = vk::PipelineRasterizationStateCreateInfo::default()
            .polygon_mode(vk::PolygonMode::FILL)
            .cull_mode(vk::CullModeFlags::NONE)
            .front_face(vk::FrontFace::COUNTER_CLOCKWISE)
            .line_width(1.0);
        let samples = if surface == Surface::Flat { vk::SampleCountFlags::TYPE_1 } else { self.gpu.mesh_samples };
        let ms = vk::PipelineMultisampleStateCreateInfo::default().rasterization_samples(samples);
        let attach = [blend.unwrap_or(
            vk::PipelineColorBlendAttachmentState::default().blend_enable(false).color_write_mask(vk::ColorComponentFlags::RGBA),
        )];
        let cb = vk::PipelineColorBlendStateCreateInfo::default().attachments(&attach);
        let dynamic = [vk::DynamicState::VIEWPORT, vk::DynamicState::SCISSOR];
        let dyn_state = vk::PipelineDynamicStateCreateInfo::default().dynamic_states(&dynamic);
        let formats = [format];
        let mut rendering = vk::PipelineRenderingCreateInfo::default().color_attachment_formats(&formats);
        if surface != Surface::Flat {
            rendering = rendering.depth_attachment_format(self.gpu.depth_format);
        }
        let info = vk::GraphicsPipelineCreateInfo::default()
            .depth_stencil_state(&z)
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
            #[cfg(target_os = "macos")]
            self.gpu.device.destroy_pipeline(self.bgra, None);
            for p in self.fills.into_iter().chain([self.ink, self.ink_depth, self.ink_flat, self.vinyl_flat, self.vinyl_depth, self.blur, self.mask_fill, self.mask_blur, self.composite, self.resolve, self.opaque, self.mesh, self.mesh_depth, self.flat_with_depth]).chain(self.dreams.borrow().iter().flatten().copied()) {
                d.destroy_pipeline(p, None);
            }
            d.destroy_shader_module(self.full_v, None);
        }
    }
}
