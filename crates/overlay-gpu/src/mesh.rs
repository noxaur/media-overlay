//! Static indexed geometry. Upload once, independently of changing layer textures.
use std::rc::Rc;

use ash::vk;

use crate::device::Gpu;
use crate::mem::Buffer;

pub struct Mesh {
    pub buffer: Buffer,
    pub index_offset: u64,
    pub count: u32,
}

impl Mesh {
    pub fn upload(gpu: &Rc<Gpu>, data: &[u8]) -> Result<Self, String> {
        let (header, bytes) = data.split_at_checked(4).ok_or("missing mesh header")?;
        let vertices = u32::from_le_bytes(header.try_into().unwrap());
        let index_offset = u64::from(vertices) * 8;
        let indices = bytes.get(index_offset as usize..).ok_or("missing mesh vertices")?;
        if indices.is_empty() || !indices.len().is_multiple_of(6)
            || indices.as_chunks::<2>().0.iter().any(|i| u32::from(u16::from_le_bytes(*i)) >= vertices)
        {
            return Err("invalid triangle indices".into());
        }
        let buffer = Buffer::new(gpu, bytes.len() as u64, vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::INDEX_BUFFER)?;
        buffer.write(0, bytes);
        Ok(Self { buffer, index_offset, count: (indices.len() / 2) as u32 })
    }
}
