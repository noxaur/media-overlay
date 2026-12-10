//! Font file bytes: compiled in, or memory-mapped from disk so a 200 MB emoji font costs only the
//! pages actually touched.

use std::fs::File;
use std::path::Path;

use memmap2::Mmap;

/// Immutable font bytes.
pub enum Blob {
    Static(&'static [u8]),
    Mapped(Mmap),
    Owned(Vec<u8>),
}

impl Blob {
    /// Maps `path` read-only, or reads it whole when mapping fails.
    pub fn open(path: &Path) -> Option<Blob> {
        let file = File::open(path).ok()?;
        // SAFETY: fonts on disk are not expected to change while mapped (system and user font folders).
        match unsafe { Mmap::map(&file) } {
            Ok(m) => Some(Blob::Mapped(m)),
            Err(_) => std::fs::read(path).ok().filter(|v| !v.is_empty()).map(Blob::Owned),
        }
    }

    pub fn bytes(&self) -> &[u8] {
        match self {
            Blob::Static(s) => s,
            Blob::Mapped(m) => m,
            Blob::Owned(v) => v,
        }
    }
}

impl AsRef<[u8]> for Blob {
    fn as_ref(&self) -> &[u8] {
        self.bytes()
    }
}
