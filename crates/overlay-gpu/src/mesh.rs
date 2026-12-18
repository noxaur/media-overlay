//! Static indexed geometry. Upload once, independently of changing layer textures.
use std::rc::Rc;

use ash::vk;

use crate::device::Gpu;
use crate::mem::Buffer;

pub struct Mesh {
    pub buffer: Buffer,
    pub index_offset: u64,
    pub count: u32,
    /// Consecutive index ranges with the same opacity. Keep the acrylic in its
    /// original draw order, including when a solid primitive follows it.
    pub runs: Vec<(std::ops::Range<u32>, bool)>,
    #[cfg(target_os = "macos")]
    pub bounds: [[i16; 2]; 3],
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
        let mut runs: Vec<(std::ops::Range<u32>, bool)> = Vec::new();
        for triangle in indices.as_chunks::<6>().0 {
            let opaque = triangle.as_chunks::<2>().0.iter().all(|i| {
                let at = usize::from(u16::from_le_bytes(*i)) * 8 + 6;
                i16::from_le_bytes([bytes[at], bytes[at + 1]]) != 6
            });
            if runs.last().is_none_or(|(_, solid)| *solid != opaque) {
                let first = runs.last().map_or(0, |(r, _)| r.end);
                runs.push((first..first, opaque));
            }
            runs.last_mut().unwrap().0.end += 3;
        }
        let buffer = Buffer::new(gpu, bytes.len() as u64, vk::BufferUsageFlags::VERTEX_BUFFER | vk::BufferUsageFlags::INDEX_BUFFER)?;
        buffer.write(0, bytes);
        #[cfg(target_os = "macos")]
        let bounds = {
            let mut bounds = [[i16::MAX, i16::MIN]; 3];
            for vertex in bytes[..index_offset as usize].as_chunks::<8>().0 {
                for (axis, pair) in bounds.iter_mut().zip(vertex.as_chunks::<2>().0) {
                    let n = i16::from_le_bytes(*pair);
                    *axis = [axis[0].min(n), axis[1].max(n)];
                }
            }
            bounds
        };
        Ok(Self {
            buffer, runs, index_offset, count: (indices.len() / 2) as u32,
            #[cfg(target_os = "macos")]
            bounds,
        })
    }
}
