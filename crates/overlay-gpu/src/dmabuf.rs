//! Linux only, for speed: finished frames as DMA-BUFs, so the system compositor (or GTK) reads the GPU's
//! own memory instead of a copy made by the CPU. This is the one place the renderer knows about an OS.

use std::os::fd::{AsFd, FromRawFd, OwnedFd, RawFd};
use std::rc::Rc;

use ash::vk;

use crate::device::Gpu;
use crate::mem::Texture;

/// DRM_FORMAT_ABGR8888: R, G, B, A bytes in memory order (Vulkan's R8G8B8A8).
pub const FOURCC_ABGR8888: u32 = u32::from_le_bytes(*b"AB24");

/// What a consumer needs to import an exported image.
pub struct Export {
    pub fd: OwnedFd,
    pub modifier: u64,
    pub offset: u64,
    pub stride: u64,
}

/// The modifiers this GPU can render R8G8B8A8 into as a single plane.
pub fn modifiers(gpu: &Gpu) -> Vec<u64> {
    unsafe {
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default();
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        gpu.instance.get_physical_device_format_properties2(gpu.phys, vk::Format::R8G8B8A8_UNORM, &mut props);
        let n = list.drm_format_modifier_count as usize;
        let mut mods = vec![vk::DrmFormatModifierPropertiesEXT::default(); n];
        let mut list = vk::DrmFormatModifierPropertiesListEXT::default().drm_format_modifier_properties(&mut mods);
        let mut props = vk::FormatProperties2::default().push_next(&mut list);
        gpu.instance.get_physical_device_format_properties2(gpu.phys, vk::Format::R8G8B8A8_UNORM, &mut props);
        mods.iter()
            .filter(|m| m.drm_format_modifier_plane_count == 1 && m.drm_format_modifier_tiling_features.contains(vk::FormatFeatureFlags::COLOR_ATTACHMENT))
            .map(|m| m.drm_format_modifier)
            .collect()
    }
}

/// An R8G8B8A8 image the GPU renders into and exports, laid out with one of `allowed` modifiers (the
/// consumer's; the driver picks the best).
pub fn exportable(gpu: &Rc<Gpu>, width: u32, height: u32, allowed: &[u64]) -> Result<Rc<Texture>, String> {
    let Some(fns) = gpu.dmabuf.as_ref() else { return Err("no DMA-BUF export on this GPU".into()) };
    let ours = modifiers(gpu);
    let mods: Vec<u64> = ours.into_iter().filter(|m| allowed.contains(m)).collect();
    if mods.is_empty() {
        return Err("no modifier both sides support".into());
    }
    unsafe {
        let d = &gpu.device;
        let mut list = vk::ImageDrmFormatModifierListCreateInfoEXT::default().drm_format_modifiers(&mods);
        let mut ext = vk::ExternalMemoryImageCreateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let info = vk::ImageCreateInfo::default()
            .image_type(vk::ImageType::TYPE_2D)
            .format(vk::Format::R8G8B8A8_UNORM)
            .extent(vk::Extent3D { width, height, depth: 1 })
            .mip_levels(1)
            .array_layers(1)
            .samples(vk::SampleCountFlags::TYPE_1)
            .tiling(vk::ImageTiling::DRM_FORMAT_MODIFIER_EXT)
            .usage(vk::ImageUsageFlags::COLOR_ATTACHMENT | vk::ImageUsageFlags::TRANSFER_SRC)
            .sharing_mode(vk::SharingMode::EXCLUSIVE)
            .initial_layout(vk::ImageLayout::UNDEFINED)
            .push_next(&mut list)
            .push_next(&mut ext);
        let image = d.create_image(&info, None).map_err(|e| format!("exportable image: {e}"))?;
        let req = d.get_image_memory_requirements(image);
        let Some(ty) = gpu.memory_type(req.memory_type_bits, vk::MemoryPropertyFlags::DEVICE_LOCAL) else {
            d.destroy_image(image, None);
            return Err("no memory for an exportable image".into());
        };
        let mut dedicated = vk::MemoryDedicatedAllocateInfo::default().image(image);
        let mut export = vk::ExportMemoryAllocateInfo::default().handle_types(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT);
        let alloc = vk::MemoryAllocateInfo::default().allocation_size(req.size).memory_type_index(ty).push_next(&mut dedicated).push_next(&mut export);
        let mem = match d.allocate_memory(&alloc, None) {
            Ok(m) => m,
            Err(e) => {
                d.destroy_image(image, None);
                return Err(format!("exportable memory: {e}"));
            }
        };
        if let Err(e) = d.bind_image_memory(image, mem, 0) {
            d.destroy_image(image, None);
            d.free_memory(mem, None);
            return Err(format!("bind: {e}"));
        }
        let fd: RawFd = match fns
            .fd
            .get_memory_fd(&vk::MemoryGetFdInfoKHR::default().memory(mem).handle_type(vk::ExternalMemoryHandleTypeFlags::DMA_BUF_EXT))
        {
            Ok(fd) => fd,
            Err(e) => {
                d.destroy_image(image, None);
                d.free_memory(mem, None);
                return Err(format!("export fd: {e}"));
            }
        };
        let fd = OwnedFd::from_raw_fd(fd);
        let mut mp = vk::ImageDrmFormatModifierPropertiesEXT::default();
        if let Err(e) = fns.modifier.get_image_drm_format_modifier_properties(image, &mut mp) {
            d.destroy_image(image, None);
            d.free_memory(mem, None);
            return Err(format!("modifier of an exported image: {e}"));
        }
        let layout = d.get_image_subresource_layout(
            image,
            vk::ImageSubresource::default().aspect_mask(vk::ImageAspectFlags::MEMORY_PLANE_0_EXT),
        );
        let mut tex = match Texture::wrap(gpu, image, mem, width, height, 1, vk::Format::R8G8B8A8_UNORM) {
            Ok(t) => t,
            Err(e) => {
                d.destroy_image(image, None);
                d.free_memory(mem, None);
                return Err(e);
            }
        };
        Rc::get_mut(&mut tex).expect("a new texture").export =
            Some(Export { fd, modifier: mp.drm_format_modifier, offset: layout.offset, stride: layout.row_pitch });
        Ok(tex)
    }
}

/// A finished frame in an exported image. The image isn't drawn into again until `release` is dropped
/// (when the consumer is done with it). `fd` is the consumer's own copy of the image's file descriptor:
/// keep it open as long as the consumer may read the image, even if the renderer itself goes away.
pub struct DmabufFrame {
    pub width: u32,
    pub height: u32,
    pub fourcc: u32,
    pub modifier: u64,
    pub fd: OwnedFd,
    pub offset: u64,
    pub stride: u64,
    pub release: Release,
}

/// Hands an output image back to the renderer when dropped. Safe to drop on any thread.
pub struct Release(pub(crate) std::sync::Arc<std::sync::atomic::AtomicBool>);

impl Drop for Release {
    fn drop(&mut self) {
        self.0.store(false, std::sync::atomic::Ordering::Release);
    }
}

impl DmabufFrame {
    pub(crate) fn of(tex: &Texture, busy: std::sync::Arc<std::sync::atomic::AtomicBool>) -> Option<DmabufFrame> {
        let e = tex.export.as_ref()?;
        let fd = e.fd.as_fd().try_clone_to_owned().ok()?;
        Some(DmabufFrame {
            width: tex.width,
            height: tex.height,
            fourcc: FOURCC_ABGR8888,
            modifier: e.modifier,
            fd,
            offset: e.offset,
            stride: e.stride,
            release: Release(busy),
        })
    }
}
