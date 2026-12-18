//! Persistently mapped buffers and textures with dedicated Vulkan allocations.

use std::cell::{Cell, RefCell};
use std::rc::Rc;

use ash::vk;
use overlay_draw::Image;

use crate::device::{Gpu, SamplerKind, SAMPLER_KINDS};

enum Resource {
    Buffer(vk::Buffer),
    Image(vk::Image),
}

/// Owns a newly created resource and any memory allocated for it until construction succeeds.
struct PendingAllocation<'a> {
    device: &'a ash::Device,
    resource: Resource,
    memory: vk::DeviceMemory,
}

impl<'a> PendingAllocation<'a> {
    fn new(device: &'a ash::Device, resource: Resource) -> Self {
        Self { device, resource, memory: vk::DeviceMemory::null() }
    }

    fn allocate(&mut self, size: u64, memory_type: u32) -> Result<vk::DeviceMemory, vk::Result> {
        let info = vk::MemoryAllocateInfo::default().allocation_size(size).memory_type_index(memory_type);
        self.memory = unsafe { self.device.allocate_memory(&info, None)? };
        Ok(self.memory)
    }

    fn commit(self) {
        // The completed Buffer or Texture now owns both handles.
        std::mem::forget(self);
    }
}

impl Drop for PendingAllocation<'_> {
    fn drop(&mut self) {
        unsafe {
            match self.resource {
                Resource::Buffer(buffer) => self.device.destroy_buffer(buffer, None),
                Resource::Image(image) => self.device.destroy_image(image, None),
            }
            // vkFreeMemory accepts VK_NULL_HANDLE before allocation succeeds.
            self.device.free_memory(self.memory, None);
        }
    }
}

/// Host-coherent memory mapped for the buffer's lifetime.
pub struct Buffer {
    gpu: Rc<Gpu>,
    pub(crate) buf: vk::Buffer,
    memory: vk::DeviceMemory,
    allocation: u64,
    pub(crate) size: u64,
    mapped: *mut u8,
}

impl Buffer {
    pub fn new(gpu: &Rc<Gpu>, size: u64, usage: vk::BufferUsageFlags) -> Result<Buffer, String> {
        let size = size.max(16);
        let device = &gpu.device;
        let info = vk::BufferCreateInfo::default().size(size).usage(usage).sharing_mode(vk::SharingMode::EXCLUSIVE);
        unsafe {
            let buf = device.create_buffer(&info, None).map_err(|e| format!("buffer: {e}"))?;
            let mut pending = PendingAllocation::new(device, Resource::Buffer(buf));
            let requirements = device.get_buffer_memory_requirements(buf);
            let flags = vk::MemoryPropertyFlags::HOST_VISIBLE | vk::MemoryPropertyFlags::HOST_COHERENT;
            let memory_type = |flags| gpu.memory_type(requirements.memory_type_bits, flags);
            let cached = if usage.contains(vk::BufferUsageFlags::TRANSFER_DST) {
                memory_type(flags | vk::MemoryPropertyFlags::HOST_CACHED)
            } else {
                None
            };
            let index = cached.or_else(|| memory_type(flags)).ok_or("no host-visible memory")?;
            let allocation = requirements.size;
            let memory = pending.allocate(allocation, index).map_err(|e| format!("buffer memory: {e}"))?;
            device.bind_buffer_memory(buf, memory, 0).map_err(|e| format!("bind buffer memory: {e}"))?;
            let mapped = device.map_memory(memory, 0, vk::WHOLE_SIZE, vk::MemoryMapFlags::empty())
                .map_err(|e| format!("map buffer memory: {e}"))?.cast();
            gpu.allocations.add(allocation);
            pending.commit();
            Ok(Buffer { gpu: gpu.clone(), buf, memory, allocation, size, mapped })
        }
    }

    pub fn write(&self, offset: u64, bytes: &[u8]) {
        assert!(offset <= self.size && bytes.len() as u64 <= self.size - offset);
        unsafe { std::ptr::copy_nonoverlapping(bytes.as_ptr(), self.mapped.add(offset as usize), bytes.len()) }
    }

    /// Requires completed GPU writes to the mapped RGBA pixels.
    pub fn image(&self, w: u32, h: u32) -> Image {
        let pixels = u64::from(w) * u64::from(h);
        assert!(pixels <= self.size / 4);
        let n = (pixels * 4) as usize;
        Image::from_premultiplied(w, h, unsafe { std::slice::from_raw_parts(self.mapped, n) }.to_vec())
    }
}

impl Drop for Buffer {
    fn drop(&mut self) {
        unsafe {
            self.gpu.device.unmap_memory(self.memory);
            self.gpu.device.destroy_buffer(self.buf, None);
            self.gpu.device.free_memory(self.memory, None);
            self.gpu.allocations.remove(self.allocation);
        }
    }
}

/// Texture format and usage.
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

/// Image, views and current Vulkan layout.
pub struct Texture {
    pub(crate) gpu: Rc<Gpu>,
    #[cfg(target_os = "macos")]
    pub(crate) surface: Option<objc2_core_foundation::CFRetained<objc2_io_surface::IOSurfaceRef>>,
    pub(crate) image: vk::Image,
    pub(crate) view: vk::ImageView,
    /// Framebuffer attachments require a single mip level.
    level0: Option<vk::ImageView>,
    memory: vk::DeviceMemory,
    pub(crate) allocation: u64,
    pub width: u32,
    pub height: u32,
    pub mips: u32,
    pub(crate) format: vk::Format,
    pub(crate) layout: Cell<vk::ImageLayout>,
    sets: RefCell<[Option<vk::DescriptorSet>; SAMPLER_KINDS]>,
    /// DMA-BUF file descriptor and plane layout.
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
        // Only attachments discarded after each pass may use transient tile memory.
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
            let mut pending = PendingAllocation::new(&gpu.device, Resource::Image(image));
            let requirements = gpu.device.get_image_memory_requirements(image);
            let memory_type = |flags| gpu.memory_type(requirements.memory_type_bits, flags);
            let lazy = if transient { memory_type(vk::MemoryPropertyFlags::LAZILY_ALLOCATED) } else { None };
            let index = lazy.or_else(|| memory_type(vk::MemoryPropertyFlags::DEVICE_LOCAL))
                .ok_or("no device memory for an image")?;
            let memory = pending.allocate(requirements.size, index).map_err(|e| format!("image memory: {e}"))?;
            gpu.device.bind_image_memory(image, memory, 0).map_err(|e| format!("bind image memory: {e}"))?;
            let tex = Texture::wrap(gpu, image, (memory, requirements.size), width, height, mips, format)?;
            pending.commit();
            #[cfg(target_os = "macos")]
            let tex = {
                let mut tex = tex;
                Rc::get_mut(&mut tex).unwrap().surface = surface;
                tex
            };
            Ok(tex)
        }
    }

    /// # Safety
    /// The image must be bound to the supplied memory on this device and match the
    /// given dimensions, mip count and format. Ownership transfers only on success.
    pub(crate) unsafe fn wrap(
        gpu: &Rc<Gpu>,
        image: vk::Image,
        (memory, allocation): (vk::DeviceMemory, u64),
        width: u32,
        height: u32,
        mips: u32,
        format: vk::Format,
    ) -> Result<Rc<Texture>, String> {
        let create_view = |levels: u32| {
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
        let view = create_view(mips)?;
        let level0 = if mips > 1 {
            Some(create_view(1).inspect_err(|_| gpu.device.destroy_image_view(view, None))?)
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
            memory,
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

    /// Host transfers are synchronous. Call only for a fresh upload or after the readback fence.
    fn host_transfer(&self) -> Option<(&ash::ext::host_image_copy::Device, vk::ImageSubresourceLayers, vk::Extent3D)> {
        let host = self.gpu.host_copy.as_ref()?;
        assert_eq!(self.format, vk::Format::R8G8B8A8_UNORM);
        let old = self.layout.get();
        if old != vk::ImageLayout::GENERAL {
            let transition = vk::HostImageLayoutTransitionInfoEXT::default()
                .image(self.image)
                .old_layout(old)
                .new_layout(vk::ImageLayout::GENERAL)
                .subresource_range(range(0, self.mips));
            unsafe { host.transition_image_layout(&[transition]).ok()? };
            self.layout.set(vk::ImageLayout::GENERAL);
        }
        let level = vk::ImageSubresourceLayers::default().aspect_mask(vk::ImageAspectFlags::COLOR).layer_count(1);
        Some((host, level, vk::Extent3D { width: self.width, height: self.height, depth: 1 }))
    }

    pub(crate) fn host_write(&self, pixels: &[u8]) -> bool {
        let Some((host, level, extent)) = self.host_transfer() else { return false };
        assert_eq!(pixels.len(), self.width as usize * self.height as usize * 4);
        let regions = [vk::MemoryToImageCopyEXT::default()
            .host_pointer(pixels.as_ptr().cast())
            .image_subresource(level)
            .image_extent(extent)];
        let copy = vk::CopyMemoryToImageInfoEXT::default()
            .dst_image(self.image)
            .dst_image_layout(vk::ImageLayout::GENERAL)
            .regions(&regions);
        unsafe { host.copy_memory_to_image(&copy).is_ok() }
    }

    pub(crate) fn host_read(&self) -> Option<Vec<u8>> {
        let (host, level, extent) = self.host_transfer()?;
        let mut out = vec![0u8; self.width as usize * self.height as usize * 4];
        let regions = [vk::ImageToMemoryCopyEXT::default()
            .host_pointer(out.as_mut_ptr().cast())
            .image_subresource(level)
            .image_extent(extent)];
        let copy = vk::CopyImageToMemoryInfoEXT::default()
            .src_image(self.image)
            .src_image_layout(vk::ImageLayout::GENERAL)
            .regions(&regions);
        unsafe { host.copy_image_to_memory(&copy).ok()? };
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
            self.gpu.retired_sets.borrow_mut().extend(self.sets.get_mut().iter().flatten().copied());
            self.gpu.device.destroy_image_view(self.view, None);
            if let Some(v) = self.level0 {
                self.gpu.device.destroy_image_view(v, None);
            }
            self.gpu.device.destroy_image(self.image, None);
            self.gpu.device.free_memory(self.memory, None);
            self.gpu.allocations.remove(self.allocation);
        }
    }
}

pub(crate) fn range(base: u32, count: u32) -> vk::ImageSubresourceRange {
    vk::ImageSubresourceRange::default().aspect_mask(vk::ImageAspectFlags::COLOR).base_mip_level(base).level_count(count).layer_count(1)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ffi::c_void;

    enum Cleanup {
        Buffer(vk::Buffer),
        Memory(vk::DeviceMemory),
    }

    thread_local! {
        static CLEANUP: RefCell<Vec<Cleanup>> = const { RefCell::new(Vec::new()) };
    }

    unsafe extern "system" fn fail_bind(_: vk::Device, _: vk::Buffer, _: vk::DeviceMemory, _: u64) -> vk::Result {
        vk::Result::ERROR_OUT_OF_DEVICE_MEMORY
    }

    unsafe extern "system" fn fail_map(
        _: vk::Device, _: vk::DeviceMemory, _: u64, _: u64, _: vk::MemoryMapFlags, _: *mut *mut c_void,
    ) -> vk::Result {
        vk::Result::ERROR_MEMORY_MAP_FAILED
    }

    unsafe extern "system" fn destroy_buffer(_: vk::Device, buffer: vk::Buffer, _: *const vk::AllocationCallbacks<'_>) {
        CLEANUP.with_borrow_mut(|calls| calls.push(Cleanup::Buffer(buffer)));
    }

    unsafe extern "system" fn free_memory(_: vk::Device, memory: vk::DeviceMemory, _: *const vk::AllocationCallbacks<'_>) {
        CLEANUP.with_borrow_mut(|calls| calls.push(Cleanup::Memory(memory)));
    }

    #[test]
    fn failed_bind_and_map_destroy_buffer_before_freeing_memory() {
        let mut gpu = Rc::new(Gpu::new().expect("Vulkan device"));
        let device = gpu.device.clone();
        for stage in ["bind", "map"] {
            let mut dispatch = device.fp_v1_0().clone();
            if stage == "bind" {
                dispatch.bind_buffer_memory = fail_bind;
            } else {
                dispatch.map_memory = fail_map;
            }
            dispatch.destroy_buffer = destroy_buffer;
            dispatch.free_memory = free_memory;
            Rc::get_mut(&mut gpu).unwrap().device = ash::Device::from_parts_1_3(
                device.handle(), dispatch, device.fp_v1_1().clone(), device.fp_v1_2().clone(), device.fp_v1_3().clone(),
            );
            let error = Buffer::new(&gpu, 64, vk::BufferUsageFlags::TRANSFER_SRC).err().expect("injected failure");
            assert!(error.starts_with(stage), "{error}");
            let calls = CLEANUP.take();
            let [Cleanup::Buffer(buffer), Cleanup::Memory(memory)] = calls.as_slice() else {
                panic!("expected exactly one buffer destruction followed by one memory free after {stage}");
            };
            assert_ne!(*buffer, vk::Buffer::null());
            assert_ne!(*memory, vk::DeviceMemory::null());
            // Replay through the original dispatch table while the device is still live.
            unsafe {
                device.destroy_buffer(*buffer, None);
                device.free_memory(*memory, None);
            }
        }
        Rc::get_mut(&mut gpu).unwrap().device = device;
    }
}
