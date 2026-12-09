//! Font file bytes: compiled in, or memory-mapped from disk so a 200 MB emoji font costs only the
//! pages actually touched.

use std::fs::File;
use std::path::Path;

/// Immutable font bytes.
pub enum Blob {
    Static(&'static [u8]),
    Mapped(Mmap),
    Owned(Vec<u8>),
}

impl Blob {
    /// Maps `path` read-only, or reads it whole when mapping fails (e.g. a zero-length file).
    pub fn open(path: &Path) -> Option<Blob> {
        let file = File::open(path).ok()?;
        let len = file.metadata().ok()?.len();
        if len == 0 {
            return None;
        }
        if let Some(m) = Mmap::map(&file, len as usize) {
            return Some(Blob::Mapped(m));
        }
        std::fs::read(path).ok().map(Blob::Owned)
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Blob::Static(s) => s,
            Blob::Mapped(m) => m.bytes(),
            Blob::Owned(v) => v,
        }
    }
}

impl AsRef<[u8]> for Blob {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}

/// A read-only private file mapping, unmapped on drop.
pub struct Mmap {
    ptr: *mut libc::c_void,
    len: usize,
}

// The mapping is read-only and never mutated, so sharing it between threads is sound.
unsafe impl Send for Mmap {}
unsafe impl Sync for Mmap {}

impl Mmap {
    fn map(file: &File, len: usize) -> Option<Mmap> {
        use std::os::fd::AsRawFd;
        // SAFETY: a fresh read-only private mapping of an open file; checked for MAP_FAILED below.
        // Fonts on disk are not expected to change while mapped (system and user font folders).
        let ptr = unsafe { libc::mmap(std::ptr::null_mut(), len, libc::PROT_READ, libc::MAP_PRIVATE, file.as_raw_fd(), 0) };
        if ptr == libc::MAP_FAILED || ptr.is_null() {
            return None;
        }
        Some(Mmap { ptr, len })
    }

    fn bytes(&self) -> &[u8] {
        // SAFETY: `ptr` maps `len` readable bytes for as long as `self` lives.
        unsafe { std::slice::from_raw_parts(self.ptr as *const u8, self.len) }
    }
}

impl Drop for Mmap {
    fn drop(&mut self) {
        // SAFETY: unmapping exactly the region `map` created.
        unsafe {
            libc::munmap(self.ptr, self.len);
        }
    }
}
