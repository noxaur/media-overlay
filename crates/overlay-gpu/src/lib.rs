//! Media Overlay's GPU renderer: overlay-draw's `Canvas` and `Compositor` on Vulkan.
//!
//! - `flatten` and `stroke` turn curves and strokes into polygons (and `canvas` sets a line of text, laid out
//!   by overlay-text, as glyph outlines to fill like any other shape): this part runs on the CPU.
//! - `cells` cuts paths into cells so the fill shader can work out exact area coverage per pixel, with no
//!   stencil and no multisampling, in one pass per target.
//! - `canvas` records a `Canvas`'s calls as draws: gradients, pictures and the record's vinyl (a
//!   `Material`) are painted per pixel by the GPU; clips are shapes evaluated in the same pass; layers,
//!   blurs, shadows and kept pictures are textures.
//! - `renderer` keeps each scene layer as a texture, redraws it only when it changes, and composites the
//!   layers with their true 4×4 transforms, then dithers the result to 8 bits.
//! - `frame` turns a frame's recording into one command buffer; `device`, `mem`, `pipes` and `cache`
//!   are the Vulkan plumbing.
//!
//! Nothing here depends on a windowing system: the renderer hands back finished pixels, or on Linux, for
//! speed, a DMA-BUF the system can show without a copy (`dmabuf`).

mod cache;
mod canvas;
mod cells;
mod device;
mod flatten;
mod frame;
mod irect;
mod mem;
mod mesh;
mod perf;
mod pipes;
mod renderer;
mod stroke;

#[cfg(target_os = "linux")]
pub mod dmabuf;

pub use renderer::{Batch, DrawnLayer, Output, Presented, Renderer};
