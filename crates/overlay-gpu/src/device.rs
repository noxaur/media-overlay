//! The Vulkan device: instance, physical device, queue, and what every pipeline shares (descriptor set
//! layouts, the pipeline layout, samplers, a pool for per-texture descriptor sets).
//!
//! Nothing here knows about windows: the renderer draws into images, and the platform decides how they
//! reach the screen (see `dmabuf` for the Linux zero-copy hand-off).

use std::cell::RefCell;
use std::ffi::{c_char, CStr};

use ash::vk;

/// How the device begins and ends a render pass without render pass objects.
pub(crate) enum Rendering {
    Core,
    Khr(ash::khr::dynamic_rendering::Device),
}

/// Samplers by use.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum SamplerKind {
    /// Pictures and layers drawn inside a canvas: bilinear (trilinear where there are mips), edges clamped.
    Clamp,
    /// Blur passes and the compositor: transparent outside, so a layer's edge fades instead of smearing.
    Border,
    /// Scene layers placed by the compositor: trilinear, anisotropic, transparent outside, a little sharper.
    Layer,
}

pub(crate) const SAMPLER_KINDS: usize = 3;

impl SamplerKind {
    pub(crate) fn index(self) -> usize {
        self as usize
    }
}

#[cfg(target_os = "linux")]
pub(crate) struct DmabufFns {
    pub fd: ash::khr::external_memory_fd::Device,
    pub modifier: ash::ext::image_drm_format_modifier::Device,
}

pub struct Gpu {
    pub(crate) host_copy: Option<ash::ext::host_image_copy::Device>,
    pub(crate) allocations: crate::perf::Allocations,
    pub(crate) _entry: ash::Entry,
    pub(crate) instance: ash::Instance,
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    pub(crate) phys: vk::PhysicalDevice,
    pub(crate) device: ash::Device,
    pub(crate) queue: vk::Queue,
    pub(crate) family: u32,
    pub(crate) mem: vk::PhysicalDeviceMemoryProperties,
    pub(crate) rendering: Rendering,
    #[cfg(target_os = "macos")]
    pub(crate) metal_objects: bool,
    pub(crate) dual_source: bool,
    pub(crate) depth_format: vk::Format,
    pub(crate) mesh_samples: vk::SampleCountFlags,
    /// Whether exported images can be handed to a foreign queue (another driver: the compositor's).
    pub(crate) foreign_queue: bool,
    #[cfg(target_os = "linux")]
    pub(crate) dmabuf: Option<DmabufFns>,
    pub(crate) set0_layout: vk::DescriptorSetLayout,
    pub(crate) set1_layout: vk::DescriptorSetLayout,
    pub(crate) pipeline_layout: vk::PipelineLayout,
    pub(crate) samplers: [vk::Sampler; SAMPLER_KINDS],
    pub(crate) pool: vk::DescriptorPool,
    /// Sets freed back to `pool` wait here until the frame that might still use them has finished.
    pub(crate) retired_sets: RefCell<Vec<vk::DescriptorSet>>,
    /// How long a frame may take on the device before it counts as hung, in nanoseconds: two seconds on a
    /// GPU, longer on CPU drivers (Mesa's lavapipe) or slow virtual runners with MO_SLOW_GPU=1.
    pub(crate) patience: u64,
    pub name: String,
}

/// The Vulkan library: the system's loader, and on macOS MoltenVK (Vulkan on Metal), which the app bundle
/// carries in `Contents/Frameworks` and which also works on its own, without a loader.
/// `MO_VULKAN=<path>` names the library to use.
unsafe fn load() -> Result<ash::Entry, String> {
    if let Some(path) = std::env::var_os("MO_VULKAN") {
        return ash::Entry::load_from(&path).map_err(|e| format!("MO_VULKAN={}: {e}", path.to_string_lossy()));
    }
    #[cfg(target_os = "macos")]
    {
        // Bare library names are only looked for in a few system folders, so the places MoltenVK is
        // installed are tried by path: next to the executable in the app bundle, then Homebrew's and the
        // Vulkan SDK's (for `cargo run` and the tests).
        let mut paths = Vec::new();
        if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(|p| p.to_path_buf())) {
            paths.push(dir.join("../Frameworks/libMoltenVK.dylib"));
            paths.push(dir.join("libMoltenVK.dylib"));
        }
        for prefix in ["/opt/homebrew", "/usr/local"] {
            paths.push(format!("{prefix}/lib/libvulkan.1.dylib").into());
            paths.push(format!("{prefix}/lib/libMoltenVK.dylib").into());
        }
        for path in paths.iter().filter(|p| p.exists()) {
            if let Ok(entry) = ash::Entry::load_from(path) {
                return Ok(entry);
            }
        }
    }
    ash::Entry::load().map_err(|e| {
        let hint = if cfg!(target_os = "macos") { " (install MoltenVK: brew install molten-vk)" } else { " (install your GPU's Vulkan driver)" };
        format!("no Vulkan library: {e}{hint}")
    })
}

fn has(exts: &[vk::ExtensionProperties], name: &CStr) -> bool {
    exts.iter().any(|e| e.extension_name_as_c_str().is_ok_and(|n| n == name))
}

// The hosted Mac crashed during offscreen rendering with the new MoltenVK
// settings. Keep driver-default bindings and staged transfers in guests.
// Query before creating the instance, when binding mode is selected.
#[cfg(target_os = "macos")]
fn macos_guest() -> bool {
    let mut guest: libc::c_int = 0;
    let mut size = std::mem::size_of_val(&guest);
    // SAFETY: guest is writable for size bytes. No new value is supplied.
    let result = unsafe {
        libc::sysctlbyname(
            c"kern.hv_vmm_present".as_ptr(),
            std::ptr::from_mut(&mut guest).cast(),
            &mut size,
            std::ptr::null_mut(),
            0,
        )
    };
    result == 0 && guest != 0
}

impl Gpu {
    /// Opens the GPU best suited to a small always-on overlay: `MO_GPU=<index or name part>` picks one,
    /// else an integrated GPU (it drives the display on most laptops and costs least power), else any.
    pub fn new() -> Result<Gpu, String> {
        unsafe { Gpu::open() }
    }

    unsafe fn open() -> Result<Gpu, String> {
        let entry = load()?;
        let api = match entry.try_enumerate_instance_version() {
            Ok(Some(v)) => v,
            _ => vk::API_VERSION_1_0,
        };
        if api < vk::API_VERSION_1_2 {
            return Err("Vulkan 1.2 is needed".into());
        }
        let app = vk::ApplicationInfo::default()
            .application_name(c"Media Overlay")
            .engine_name(c"overlay-gpu")
            .api_version(api.min(vk::API_VERSION_1_3));
        let inst_exts = entry.enumerate_instance_extension_properties(None).unwrap_or_default();
        let mut ext_names: Vec<*const c_char> = Vec::new();
        let mut flags = vk::InstanceCreateFlags::empty();
        // MoltenVK lists itself as a portability implementation.
        if has(&inst_exts, ash::khr::portability_enumeration::NAME) {
            ext_names.push(ash::khr::portability_enumeration::NAME.as_ptr());
            flags |= vk::InstanceCreateFlags::ENUMERATE_PORTABILITY_KHR;
        }
        // MO_VK_VALIDATE=1 turns on the Khronos validation layer, when it is installed.
        let validate = std::env::var_os("MO_VK_VALIDATE").is_some()
            && entry
                .enumerate_instance_layer_properties()
                .unwrap_or_default()
                .iter()
                .any(|l| l.layer_name_as_c_str().is_ok_and(|n| n == c"VK_LAYER_KHRONOS_validation"));
        let layer_names: Vec<*const c_char> = if validate { vec![c"VK_LAYER_KHRONOS_validation".as_ptr()] } else { Vec::new() };
        // This renderer has small fixed descriptor sets. MoltenVK's argument
        // buffers retain tens of MB after the first complex frame on Apple GPUs.
        // Configure this instance only, preserving explicit driver overrides.
        #[cfg(target_os = "macos")]
        let native_mac = !macos_guest();
        #[cfg(not(target_os = "macos"))]
        let native_mac = false;
        let mut settings = Vec::new();
        let quiet = 1i32;
        let direct = vk::FALSE;
        if cfg!(target_os = "macos") && has(&inst_exts, ash::ext::layer_settings::NAME) {
            // Ash's values(&[u8]) counts bytes, but Vulkan counts typed values.
            let mut setting = vk::LayerSettingEXT::default().layer_name(c"MoltenVK");
            setting.value_count = 1;
            if std::env::var_os("MVK_CONFIG_LOG_LEVEL").is_none() {
                setting.p_values = std::ptr::from_ref(&quiet).cast();
                settings.push(setting.setting_name(c"MVK_CONFIG_LOG_LEVEL").ty(vk::LayerSettingTypeEXT::INT32));
            }
            if native_mac && std::env::var_os("MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS").is_none() {
                setting.p_values = std::ptr::from_ref(&direct).cast();
                settings.push(setting.setting_name(c"MVK_CONFIG_USE_METAL_ARGUMENT_BUFFERS").ty(vk::LayerSettingTypeEXT::BOOL32));
            }
        }
        let mut layer_settings = vk::LayerSettingsCreateInfoEXT::default().settings(&settings);
        if !settings.is_empty() {
            ext_names.push(ash::ext::layer_settings::NAME.as_ptr());
        }
        let mut info = vk::InstanceCreateInfo::default()
            .application_info(&app)
            .enabled_extension_names(&ext_names)
            .enabled_layer_names(&layer_names)
            .flags(flags);
        if !settings.is_empty() {
            info = info.push_next(&mut layer_settings);
        }
        let instance = entry.create_instance(&info, None).map_err(|e| format!("vkCreateInstance: {e}"))?;

        let phys_all = instance.enumerate_physical_devices().map_err(|e| format!("no GPUs: {e}"))?;
        let mut candidates = Vec::new();
        for (i, &p) in phys_all.iter().enumerate() {
            let props = instance.get_physical_device_properties(p);
            if props.api_version < vk::API_VERSION_1_2 {
                continue;
            }
            let exts = instance.enumerate_device_extension_properties(p).unwrap_or_default();
            let dynamic = props.api_version.min(api) >= vk::API_VERSION_1_3 || has(&exts, ash::khr::dynamic_rendering::NAME);
            let family = instance
                .get_physical_device_queue_family_properties(p)
                .iter()
                .position(|q| q.queue_flags.contains(vk::QueueFlags::GRAPHICS));
            if let (true, Some(family)) = (dynamic, family) {
                let name = props.device_name_as_c_str().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
                candidates.push((i, p, props, exts, family as u32, name));
            }
        }
        let wanted = std::env::var("MO_GPU").ok();
        let rank = |t: vk::PhysicalDeviceType| match t {
            vk::PhysicalDeviceType::INTEGRATED_GPU => 0,
            vk::PhysicalDeviceType::DISCRETE_GPU => 1,
            vk::PhysicalDeviceType::VIRTUAL_GPU => 2,
            vk::PhysicalDeviceType::CPU => 4,
            _ => 3,
        };
        let pick = match &wanted {
            Some(w) => candidates
                .iter()
                .position(|c| w.parse::<usize>().ok() == Some(c.0) || c.5.to_lowercase().contains(&w.to_lowercase())),
            None => (0..candidates.len()).min_by_key(|&k| rank(candidates[k].2.device_type)),
        };
        let Some(pick) = pick else {
            instance.destroy_instance(None);
            return Err(format!("no Vulkan 1.2 GPU with dynamic rendering{}", wanted.map(|w| format!(" matching MO_GPU={w}")).unwrap_or_default()));
        };
        let (_, phys, props, exts, family, name) = candidates.swap_remove(pick);

        // Dynamic rendering is core from 1.3; before that it is the KHR extension (MoltenVK, older drivers).
        let khr_dynamic = props.api_version.min(api) < vk::API_VERSION_1_3;
        let mut dev_exts: Vec<*const c_char> = Vec::new();
        #[cfg(target_os = "macos")]
        let metal_objects = has(&exts, ash::ext::metal_objects::NAME);
        #[cfg(target_os = "macos")]
        if metal_objects {
            dev_exts.push(ash::ext::metal_objects::NAME.as_ptr());
        }
        if khr_dynamic {
            dev_exts.push(ash::khr::dynamic_rendering::NAME.as_ptr());
        }
        if has(&exts, ash::khr::portability_subset::NAME) {
            dev_exts.push(ash::khr::portability_subset::NAME.as_ptr());
        }
        #[cfg_attr(not(target_os = "linux"), allow(unused_mut))]
        let mut foreign_queue = false;
        #[cfg(target_os = "linux")]
        let dmabuf_ok = [ash::khr::external_memory_fd::NAME, ash::ext::external_memory_dma_buf::NAME, ash::ext::image_drm_format_modifier::NAME]
            .iter()
            .all(|n| has(&exts, n));
        #[cfg(target_os = "linux")]
        if dmabuf_ok {
            dev_exts.push(ash::khr::external_memory_fd::NAME.as_ptr());
            dev_exts.push(ash::ext::external_memory_dma_buf::NAME.as_ptr());
            dev_exts.push(ash::ext::image_drm_format_modifier::NAME.as_ptr());
            if has(&exts, ash::ext::queue_family_foreign::NAME) {
                dev_exts.push(ash::ext::queue_family_foreign::NAME.as_ptr());
                foreign_queue = true;
            }
        }

        let samples = |format, usage| {
            instance.get_physical_device_image_format_properties(
                phys, format, vk::ImageType::TYPE_2D, vk::ImageTiling::OPTIMAL, usage, vk::ImageCreateFlags::empty(),
            ).map_or(vk::SampleCountFlags::empty(), |p| p.sample_counts)
        };
        let color = samples(vk::Format::R16G16B16A16_SFLOAT, vk::ImageUsageFlags::COLOR_ATTACHMENT);
        let Some((depth_format, mesh_samples)) = mesh_attachments(color, |f| samples(f, vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT)) else {
            instance.destroy_instance(None);
            return Err("no compatible Vulkan depth attachment".into());
        };
        // Avoid waking a second driver pool for staging blits on MoltenVK.
        // On Vulkan 1.2 the copy and format-query dependencies are extensions.
        let deps = [ash::khr::copy_commands2::NAME, ash::khr::format_feature_flags2::NAME];
        let mut host = vk::PhysicalDeviceHostImageCopyFeaturesEXT::default();
        if native_mac && has(&exts, ash::ext::host_image_copy::NAME)
            && (!khr_dynamic || deps.iter().all(|n| has(&exts, n)))
            && std::env::var_os("MO_STAGING").is_none()
        {
            instance.get_physical_device_features2(phys, &mut vk::PhysicalDeviceFeatures2::default().push_next(&mut host));
        }
        let usage = vk::ImageUsageFlags::HOST_TRANSFER_EXT | vk::ImageUsageFlags::SAMPLED
            | vk::ImageUsageFlags::TRANSFER_SRC | vk::ImageUsageFlags::TRANSFER_DST | vk::ImageUsageFlags::COLOR_ATTACHMENT;
        let direct_copy = host.host_image_copy == vk::TRUE && samples(vk::Format::R8G8B8A8_UNORM, usage).contains(vk::SampleCountFlags::TYPE_1);
        if direct_copy {
            dev_exts.push(ash::ext::host_image_copy::NAME.as_ptr());
            if khr_dynamic {
                dev_exts.extend(deps.map(|n| n.as_ptr()));
            }
        }
        let supported = instance.get_physical_device_features(phys);
        let dual_source = supported.dual_src_blend == vk::TRUE;
        let anisotropy = supported.sampler_anisotropy == vk::TRUE;
        let features = vk::PhysicalDeviceFeatures::default().dual_src_blend(dual_source).sampler_anisotropy(anisotropy);
        let mut dynamic = vk::PhysicalDeviceDynamicRenderingFeatures::default().dynamic_rendering(true);
        let prio = [1.0f32];
        let queues = [vk::DeviceQueueCreateInfo::default().queue_family_index(family).queue_priorities(&prio)];
        let info = vk::DeviceCreateInfo::default()
            .queue_create_infos(&queues)
            .enabled_extension_names(&dev_exts)
            .enabled_features(&features)
            .push_next(&mut dynamic);
        let info = if direct_copy { info.push_next(&mut host) } else { info };
        let device = match instance.create_device(phys, &info, None) {
            Ok(d) => d,
            Err(e) => {
                instance.destroy_instance(None);
                return Err(format!("vkCreateDevice: {e}"));
            }
        };
        let queue = device.get_device_queue(family, 0);
        let rendering = if khr_dynamic { Rendering::Khr(ash::khr::dynamic_rendering::Device::new(&instance, &device)) } else { Rendering::Core };
        #[cfg(target_os = "linux")]
        let dmabuf = dmabuf_ok.then(|| DmabufFns {
            fd: ash::khr::external_memory_fd::Device::new(&instance, &device),
            modifier: ash::ext::image_drm_format_modifier::Device::new(&instance, &device),
        });
        let mem = instance.get_physical_device_memory_properties(phys);

        // Set 0: the frame's data, read by every shader. Set 1: one sampled texture.
        let storage = |b: u32| {
            vk::DescriptorSetLayoutBinding::default()
                .binding(b)
                .descriptor_type(vk::DescriptorType::STORAGE_BUFFER)
                .descriptor_count(1)
                .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
        };
        let b0: Vec<_> = (0..5).map(storage).collect();
        let set0_layout = device
            .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b0), None)
            .map_err(|e| e.to_string())?;
        let b1 = [vk::DescriptorSetLayoutBinding::default()
            .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
            .descriptor_count(1)
            .stage_flags(vk::ShaderStageFlags::FRAGMENT)];
        let set1_layout = device
            .create_descriptor_set_layout(&vk::DescriptorSetLayoutCreateInfo::default().bindings(&b1), None)
            .map_err(|e| e.to_string())?;
        let ranges = [vk::PushConstantRange::default()
            .stage_flags(vk::ShaderStageFlags::VERTEX | vk::ShaderStageFlags::FRAGMENT)
            .offset(0)
            .size(32)];
        let sets = [set0_layout, set1_layout];
        let pipeline_layout = device
            .create_pipeline_layout(&vk::PipelineLayoutCreateInfo::default().set_layouts(&sets).push_constant_ranges(&ranges), None)
            .map_err(|e| e.to_string())?;

        let max_aniso = props.limits.max_sampler_anisotropy.min(16.0);
        let make_sampler = |kind: SamplerKind| {
            let (mode, aniso, bias) = match kind {
                SamplerKind::Clamp => (vk::SamplerAddressMode::CLAMP_TO_EDGE, false, 0.0),
                SamplerKind::Border => (vk::SamplerAddressMode::CLAMP_TO_BORDER, false, 0.0),
                // Keeps a layer seen nearly 1:1 on its sharpest level; the mips only take over when it shrinks.
                SamplerKind::Layer => (vk::SamplerAddressMode::CLAMP_TO_BORDER, anisotropy, -0.35),
            };
            let info = vk::SamplerCreateInfo::default()
                .mag_filter(vk::Filter::LINEAR)
                .min_filter(vk::Filter::LINEAR)
                .mipmap_mode(vk::SamplerMipmapMode::LINEAR)
                .address_mode_u(mode)
                .address_mode_v(mode)
                .address_mode_w(mode)
                .border_color(vk::BorderColor::FLOAT_TRANSPARENT_BLACK)
                .anisotropy_enable(aniso)
                .max_anisotropy(if aniso { max_aniso } else { 1.0 })
                .mip_lod_bias(bias)
                .min_lod(0.0)
                .max_lod(vk::LOD_CLAMP_NONE);
            device.create_sampler(&info, None)
        };
        let mut samplers = [vk::Sampler::null(); SAMPLER_KINDS];
        for (s, kind) in samplers.iter_mut().zip([SamplerKind::Clamp, SamplerKind::Border, SamplerKind::Layer]) {
            *s = make_sampler(kind).map_err(|e| e.to_string())?;
        }
        let sizes = [
            vk::DescriptorPoolSize { ty: vk::DescriptorType::COMBINED_IMAGE_SAMPLER, descriptor_count: 8192 },
            vk::DescriptorPoolSize { ty: vk::DescriptorType::STORAGE_BUFFER, descriptor_count: 64 },
        ];
        let pool = device
            .create_descriptor_pool(
                &vk::DescriptorPoolCreateInfo::default()
                    .flags(vk::DescriptorPoolCreateFlags::FREE_DESCRIPTOR_SET)
                    .max_sets(8192 + 8)
                    .pool_sizes(&sizes),
                None,
            )
            .map_err(|e| e.to_string())?;

        let slow = props.device_type == vk::PhysicalDeviceType::CPU || std::env::var("MO_SLOW_GPU").as_deref() == Ok("1");
        let patience = if slow { 120_000_000_000 } else { 2_000_000_000 };
        Ok(Gpu {
            host_copy: direct_copy.then(|| ash::ext::host_image_copy::Device::new(&instance, &device)),
            allocations: Default::default(),
            patience,
            _entry: entry,
            instance,
            phys,
            device,
            queue,
            family,
            mem,
            rendering,
            #[cfg(target_os = "macos")]
            metal_objects,
            dual_source,
            depth_format,
            mesh_samples,
            foreign_queue,
            #[cfg(target_os = "linux")]
            dmabuf,
            set0_layout,
            set1_layout,
            pipeline_layout,
            samplers,
            pool,
            retired_sets: RefCell::new(Vec::new()),
            name,
        })
    }

    pub(crate) fn memory_type(&self, bits: u32, flags: vk::MemoryPropertyFlags) -> Option<u32> {
        (0..self.mem.memory_type_count).find(|&i| bits & (1 << i) != 0 && self.mem.memory_types[i as usize].property_flags.contains(flags))
    }

    pub(crate) unsafe fn begin_rendering(&self, cb: vk::CommandBuffer, info: &vk::RenderingInfo) {
        match &self.rendering {
            Rendering::Core => self.device.cmd_begin_rendering(cb, info),
            Rendering::Khr(k) => k.cmd_begin_rendering(cb, info),
        }
    }

    pub(crate) unsafe fn end_rendering(&self, cb: vk::CommandBuffer) {
        match &self.rendering {
            Rendering::Core => self.device.cmd_end_rendering(cb),
            Rendering::Khr(k) => k.cmd_end_rendering(cb),
        }
    }

    /// A set for one texture under `sampler`.
    pub(crate) fn texture_set(&self, view: vk::ImageView, sampler: SamplerKind) -> Result<vk::DescriptorSet, String> {
        unsafe {
            let layouts = [self.set1_layout];
            let set = self
                .device
                .allocate_descriptor_sets(&vk::DescriptorSetAllocateInfo::default().descriptor_pool(self.pool).set_layouts(&layouts))
                .map_err(|e| format!("descriptor sets: {e}"))?[0];
            let image = [vk::DescriptorImageInfo::default()
                .sampler(self.samplers[sampler.index()])
                .image_view(view)
                .image_layout(vk::ImageLayout::SHADER_READ_ONLY_OPTIMAL)];
            let write = vk::WriteDescriptorSet::default()
                .dst_set(set)
                .dst_binding(0)
                .descriptor_type(vk::DescriptorType::COMBINED_IMAGE_SAMPLER)
                .image_info(&image);
            self.device.update_descriptor_sets(&[write], &[]);
            Ok(set)
        }
    }

    /// Frees sets retired before the last frame finished (call once the GPU is idle on them).
    pub(crate) fn free_retired_sets(&self) {
        let sets = std::mem::take(&mut *self.retired_sets.borrow_mut());
        if !sets.is_empty() {
            unsafe {
                let _ = self.device.free_descriptor_sets(self.pool, &sets);
            }
        }
    }
}

impl Drop for Gpu {
    fn drop(&mut self) {
        unsafe {
            let _ = self.device.device_wait_idle();
            self.free_retired_sets();
            self.device.destroy_descriptor_pool(self.pool, None);
            for s in self.samplers {
                self.device.destroy_sampler(s, None);
            }
            self.device.destroy_pipeline_layout(self.pipeline_layout, None);
            self.device.destroy_descriptor_set_layout(self.set0_layout, None);
            self.device.destroy_descriptor_set_layout(self.set1_layout, None);
            self.device.destroy_device(None);
            self.instance.destroy_instance(None);
        }
    }
}

fn mesh_attachments(
    color: vk::SampleCountFlags,
    depth: impl Fn(vk::Format) -> vk::SampleCountFlags,
) -> Option<(vk::Format, vk::SampleCountFlags)> {
    use vk::SampleCountFlags as Samples;
    [vk::Format::D32_SFLOAT, vk::Format::D16_UNORM].into_iter().find_map(|format| {
        let common = color & depth(format);
        [Samples::TYPE_4, Samples::TYPE_1].into_iter().find(|s| common.contains(*s)).map(|s| (format, s))
    })
}

#[test]
fn mesh_depth_falls_back_to_supported_format_and_sample_count() {
    use vk::SampleCountFlags as Samples;
    let color = Samples::TYPE_1 | Samples::TYPE_4;
    let depth = |format| if format == vk::Format::D16_UNORM { Samples::TYPE_1 } else { Samples::empty() };
    assert_eq!(mesh_attachments(color, depth), Some((vk::Format::D16_UNORM, Samples::TYPE_1)));
    assert_eq!(mesh_attachments(color, |_| color), Some((vk::Format::D32_SFLOAT, Samples::TYPE_4)));
}
