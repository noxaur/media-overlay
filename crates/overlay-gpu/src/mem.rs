//! Buffers and images. Every allocation is its own: the renderer keeps a few dozen images at most, so a
//! sub-allocator would only add a way to get things wrong.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ash::vk;
use overlay_draw::Image;

use crate::device::{Gpu, SamplerKind, SAMPLER_KINDS};

/// A buffer the CPU writes and the GPU reads, mapped for its whole life.
pub struct Buffer {
    gpu: Rc<Gpu>,
    pub(crate) buf: vk::Buffer,
    mem: vk::DeviceMemory,
    allocation: u64,
    pub(crate) size: u64,
    ptr: *mut u8,
}

impl Buffer {
    pub fn new(gpu: &Rc<Gpu>, size: u64, usage: vk::BufferUsageFlags) -> Result<Buffer, String> {
        let size = size.max(16);
        unsafe {
            let d = &gpu.device;
            let buf = d
                .create_buffer(&vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE), None)
                .map_err(|e| format!("buffer: {e}"))?;
            let req = d.get_buffer_memory_requirements(buf);
            let flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            // Read back by the CPU: cached memory where there is some.
            let cached = usage.contains(vk::BufferUsageFlags::TRANSFER_DST)
                .then(|| gpu.memory_type(req.memory_type_bits, flags | vk::MemoryPropertyFlags::HOST_CACHED))
                .flatten();
            let Some(ty) = cached.or_else(|| gpu.memory_type(req.memory_type_bits, flags)) else {
                d.destroy_buffer(buf, None);
                return Err("no host-visible memory".into());
            };
            let mem = match d.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None) {
                Ok(m) => m,
                Err(e) => {
                    d.destroy_buffer(buf, None);
                    return Err(format!("buffer memory: {e}"));
                }
            };
            d.bind_buffer_memory(buf, mem, 0).map_err(|e| e.to_string())?;
            let ptr = d.map_memory(mem, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty()).map_err(|e| e.to_string())? as *mut u8;
            gpu.allocations.add(req.size);
            Ok(Buffer { allocation: req.size, gpu: gpu.clone(), buf, mem, size, ptr })
        }
    }

    pub fn write(&self, offset: u64, bytes: &[u8]) {
        assert!(offset + bytes.len() as u64 <= self.size);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.ptr.add(offset as usize), bytes.len()) }
    }

    /// The first `w × h` RGBA pixels, as a picture.
    pub fn image(&self, w: u32, h: u32) -> Image {
        let n = (w * h * 4) as usize;
        assert!(n as u64 <= self.size);
        Image::from_premultiplied(w, h, unsafe { std::slice::from_raw_parts(self.ptr, n) }.to_vec())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            self.gpu.device.unmap_memory(self.mem);
            self.gpu.device.destroy_buffer(self.buf, None);
            self.gpu.device.free_memory(self.mem, None);
            self.gpu.allocations.remove(self.allocation);
        }
    }
}

/// How an image is made.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    #[cfg(target_os = "macos")]
    Surface,
    Depth,
    Multisample,
    /// Drawn into and read from: canvas targets, scene layers, blur scratch. RGBA16F.
    Target,
    /// White shape coverage only, stored at the same precision as an RGBA16F channel.
    Mask,
    /// Premultiplied grey and coverage for monochrome outlines.
    Ink,
    /// Pixels from the CPU (cover art, emoji): RGBA8, premultiplied.
    Picture,
    /// The finished frame: RGBA8, premultiplied, read by the CPU or the system.
    Output,
}

/// A GPU image with a view, its layout tracked so passes can move it between uses.
pub struct Texture {
    pub(crate) gpu: Rc<Gpu>,
    #[cfg(target_os = "macos")]
    pub(crate) surface: Option<objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>>,
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    /// Level 0 alone, to draw into (an attachment has one level); None when there is only one level.
    level0: Option<vk::ImageView>,
    mem: vk::DeviceMemory,
    pub(crate) allocation: u64,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub(crate) format: vk::Format,
    pub(crate) layout: Cell<vk::ImageLayout>,
    sets: RefCell<[Option<vk::DescriptorSet>; SAMPLER_KINDS]>,
    /// For an exported image: the memory's file descriptor and its plane layout (see `dmabuf`).
    #[cfg(target_os = "linux")]
    pub(crate) export: Option<crate::dmabuf::Export>,
}

pub(crate) fn mip_levels(w: u32, h: u32) -> u32 {
    32 - w.max(h).max(1).leading_zeros()
}

impl Texture {
    pub fn new(gpu: &Rc<Gpu>, width: u32, height: u32, kind: Kind, mips: bool) -> Result<Rc<Texture>, String> {
        Self::with_levels(gpu, width, height, kind, if mips { u32::MAX } else { 1 })
    }

    pub fn with_levels(gpu: &Rc<Gpu>, width: u32, height: u32, kind: Kind, levels: u32) -> Result<Rc<Texture>, String> {
        let (width, height) = (width.clamp(1, 8192), height.clamp(1, 8192));
        let format = match kind {
            #[cfg(target_os = "macos")]
            Kind::Surface => vk::Format::B8G8R8A8_UNORM,
            Kind::Mask => vk::Format::R16_SFLOAT,
            Kind::Ink => vk::Format::R16G16_SFLOAT,
            Kind::Depth => gpu.depth_format,
            Kind::Target | Kind::Multisample => vk::Format::R16G16B16A16_SFLOAT,
            Kind::Picture | Kind::Output => vk::Format::R8G8B8A8_UNORM,
        };
        let mips = levels.clamp(1, mip_levels(width, height));
        let samples = if matches!(kind, Kind::Depth | Kind::Multisample) { gpu.mesh_samples } else { vk::SampleCountFlags::TYPE_1 };
        let usage = match kind {
            #[cfg(target_os = "macos")]
            Kind::Surface => vk::ImageUsageFlags::COLOR_ATTACHMENT,
            Kind::Mask => vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::SAMPLED,
            Kind::Depth => vk::ImageUsageFlags::DEPTH_STENCIL_ATTACHMENT,
            Kind::Multisample => vk::ImageUsageFlags::COLOR_ATTACHMENT,
            _ => vk::ImageUsageFlags::SAMPLED
                | vk::ImageUsageFlags::TRANSFER_SRC
                | vk::ImageUsageFlags::TRANSFER_DST
                | if kind == Kind::Picture { vk::ImageUsageFlags::empty() } else { vk::ImageUsageFlags::COLOR_ATTACHMENT },
        };
        // Depth and MSAA color are cleared at pass start and discarded at pass end.
        // Tile GPUs can keep them entirely on chip. Other devices use ordinary memory.
        let transient = cfg!(target_os = "macos") && matches!(kind, Kind::Depth | Kind::Multisample)
            && gpu.memory_type(u32::MAX, vk::MemoryPropertyFlags::LAZILY_ALLOCATED).is_some();
        let usage = if transient { usage | vk::ImageUsageFlags::TRANSIENT_ATTACHMENT } else { usage };
        let usage = if gpu.host_copy.is_some() && matches!(kind, Kind::Picture | Kind::Output) {
            usage | vk::ImageUsageFlags::HOST_TRANSFER_EXT
        } else {
            usage
        };
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(format)
            .extent(vk::Extent3D { width, height, depth: 1 })
            .mip_levels(mips)
            .array_layers(1)
            .samples(samples)
            .tiling(vk::ImageTiling::OPTIMAL)
            .usage(usage)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED);
        #[cfg(target_os = "macos")]
        let surface = if kind == Kind::Surface { Some(crate::iosurface::allocate(width, height)?) } else { None };
        #[cfg(target_os = "macos")]
        let mut import = vk::ImportMetalIOSurfaceInfoEXT::default();
        #[cfg(target_os = "macos")]
        let info = if let Some(s) = &surface {
            import.io_surface = std::ptr::from_ref(&**s).cast_mut().cast();
            info.push_next(&mut import)
        } else {
            info
        };
        unsafe {
            let image = gpu.device.create_image(&info, None).map_err(|e| format!("image {width}×{height}: {e}"))?;
            let req = gpu.device.get_image_memory_requirements(image);
            let lazy = if transient { gpu.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::LAZILY_ALLOCATED) } else { None };
            let Some(ty) = lazy.or_else(|| gpu.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL)) else {
                gpu.device.destroy_image(image, None);
                return Err("no device memory for an image".into());
            };
            let mem = match gpu.device.allocate_memory(&vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty), None) {
                Ok(m) => m,
                Err(e) => {
                    gpu.device.destroy_image(image, None);
                    return Err(format!("image memory: {e}"));
                }
            };
            if let Err(e) = gpu.device.bind_image_memory(image, mem, 0) {
                gpu.device.destroy_image(image, None);
                gpu.device.free_memory(mem, None);
                return Err(e.to_string());
            }
            let tex = Texture::wrap(gpu, image, (mem, req.size), width, height, mips, format).inspect_err(|_| {
                gpu.device.destroy_image(image, None);
                gpu.device.free_memory(mem, None);
            })?;
            #[cfg(target_os = "macos")]
            let tex = {
                let mut tex = tex;
                Rc::get_mut(&mut tex).unwrap().surface = surface;
                tex
            };
            Ok(tex)
        }
    }

    /// Takes ownership of `image` and `mem`.
    pub(crate) unsafe fn wrap(
        gpu: &Rc<Gpu>,
        image: vk::Image,
        (mem, allocation): (vk::DeviceMemory, u64),
        width: u32,
        height: u32,
        mips: u32,
        format: vk::Format,
    ) -> Result<Rc<Texture>, String> {
        let make = |levels: u32| {
            gpu.device
                .create_image_view(
                    &vk::ImageViewCreateInfo::default()
                        .image(image)
                        .view_type(vk::ImageViewType::TYPE_2D)
                        .format(format)
                        .subresource_range(if format == gpu.depth_format { range(0, levels).aspect_mask(vk::ImageAspectFlags::DEPTH) } else { range(0, levels) }),
                    None,
                )
                .map_err(|e| format!("image view: {e}"))
        };
        let view = make(mips)?;
        let level0 = if mips > 1 {
            Some(make(1).inspect_err(|_| gpu.device.destroy_image_view(view, None))?)
        } else {
            None
        };
        gpu.allocations.add(allocation);
        Ok(Rc::new(Texture {
            allocation,
            #[cfg(target_os = "macos")]
            surface: None,
            gpu: gpu.clone(),
            image,
            view,
            level0,
            mem,
            width,
            height,
            mips,
            format,
            layout: Cell::new(vk::ImageLayout::UNDEFINED),
            sets: RefCell::new([None; SAMPLER_KINDS]),
            #[cfg(target_os = "linux")]
            export: None,
        }))
    }

    /// Writes level 0 from the CPU (VK_EXT_host_image_copy): no staging buffer, no transfer commands.
    pub(crate) fn host_write(&self, pixels: &[u8]) -> bool {
        let Some(h) = &self.gpu.host_copy else { return false };
        assert_eq!(self.format, vk::Format::R8G8B8A8_UNORM);
        assert_eq!(pixels.len(), self.width as usize * self.height as usize * 4);
        // Newly allocated picture, no outstanding GPU access. Copy is synchronous.
        unsafe {
            let t = [vk::HostImageLayoutTransitionInfoEXT::default()
                .image(self.image)
                .old_layout(vk::ImageLayout::UNDEFINED)
                .new_layout(vk::ImageLayout::GENERAL)
                .subresource_range(range(0, self.mips))];
            if h.transition_image_layout(&t).is_err() {
                return false;
            }
            let r = [vk::MemoryToImageCopyEXT::default()
                .host_pointer(pixels.as_ptr().cast())
                .image_subresource(
                    vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(0).layer_count(1),
                )
                .image_extent(vk::Extent3D { width: self.width, height: self.height, depth: 1 })];
            self.layout.set(vk::ImageLayout::GENERAL);
            if h.copy_memory_to_image(
                &vk::CopyMemoryToImageInfoEXT::default()
                    .dst_image(self.image)
                    .dst_image_layout(vk::ImageLayout::GENERAL)
                    .regions(&r),
            )
            .is_err()
            {
                return false;
            }
        }
        true
    }

    /// Reads level 0 to the CPU once the GPU is done with it.
    pub(crate) fn host_read(&self) -> Option<Vec<u8>> {
        let h = self.gpu.host_copy.as_ref()?;
        assert_eq!(self.format, vk::Format::R8G8B8A8_UNORM);
        let mut out = vec![0u8; (self.width * self.height * 4) as usize];
        // The readback owns this image and has already waited for its fence.
        unsafe {
            let old = self.layout.get();
            if old != vk::ImageLayout::GENERAL {
                let t = [vk::HostImageLayoutTransitionInfoEXT::default()
                    .image(self.image)
                    .old_layout(old)
                    .new_layout(vk::ImageLayout::GENERAL)
                    .subresource_range(range(0, self.mips))];
                h.transition_image_layout(&t).ok()?;
                self.layout.set(vk::ImageLayout::GENERAL);
            }
            let r = [vk::ImageToMemoryCopyEXT::default()
                .host_pointer(out.as_mut_ptr().cast())
                .image_subresource(
                    vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).mip_level(0).layer_count(1),
                )
                .image_extent(vk::Extent3D { width: self.width, height: self.height, depth: 1 })];
            h.copy_image_to_memory(
                &vk::CopyImageToMemoryInfoEXT::default()
                    .src_image(self.image)
                    .src_image_layout(vk::ImageLayout::GENERAL)
                    .regions(&r),
            )
            .ok()?;
        }
        Some(out)
    }

    pub(crate) fn attach_view(&self) -> vk::ImageView {
        self.level0.unwrap_or(self.view)
    }

    /// The descriptor set that samples this texture with `sampler`.
    pub(crate) fn set(&self, sampler: SamplerKind) -> vk::DescriptorSet {
        let mut sets = self.sets.borrow_mut();
        if let Some(s) = sets[sampler.index()] {
            return s;
        }
        let s = self.gpu.texture_set(self.view, sampler).expect("descriptor set");
        sets[sampler.index()] = Some(s);
        s
    }
}

impl Drop for Texture {
    fn drop(&mut self) {
        unsafe {
            let sets: Vec<_> = self.sets.borrow().iter().flatten().copied().collect();
            self.gpu.retired_sets.borrow_mut().extend(sets);
            self.gpu.device.destroy_image_view(self.view, None);
            if let Some(v) = self.level0 {
                self.gpu.device.destroy_image_view(v, None);
            }
            self.gpu.device.destroy_image(self.image, None);
            self.gpu.device.free_memory(self.mem, None);
            self.gpu.allocations.remove(self.allocation);
        }
    }
}

pub(crate) fn range(base: u32, count: u32) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).base_mip_level(base).level_count(count).layer_count(1)
}
