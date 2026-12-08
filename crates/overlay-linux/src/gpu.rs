//! Everything on Linux is drawn by overlay-gpu (Vulkan), through one renderer shared by the overlay, the
//! panels and the tray icon. The overlay's frames stay in GPU memory and reach GTK as DMA-BUFs where both
//! sides can (no copy), else as pixels; the panels and the icon are read back as pixels (they are small,
//! and the tray protocol wants pixels anyway).
//!
//! When there is no usable Vulkan GPU, or with `MO_RENDERER=cpu`, `with` gives nothing and callers draw
//! with overlay-raster instead. `MO_DMABUF=0` forces the overlay's read-back.

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::{gdk, glib};
use overlay_core::geom::Size;
use overlay_draw::{Canvas, Compositor, Image};
use overlay_gpu::dmabuf::FOURCC_ABGR8888;
use overlay_gpu::{Output, Presented, Renderer};

pub struct Gpu {
    renderer: Renderer,
    output: Output,
    /// Set when the device failed (lost on suspend, say): the renderer is started again.
    failed: bool,
}

enum Slot {
    Untried,
    Ready(Box<Gpu>),
    Off,
}

/// Times the renderer may be started again after failing before the CPU takes over for good.
const RESTARTS: u32 = 3;

thread_local! {
    static GPU: RefCell<Slot> = const { RefCell::new(Slot::Untried) };
    static RESTARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Runs `f` with the shared renderer, starting it on first use. None when drawing on the CPU (no GPU,
/// `MO_RENDERER=cpu`, or a draw already under way on this thread).
pub fn with<R>(f: impl FnOnce(&mut Gpu) -> R) -> Option<R> {
    GPU.with(|slot| {
        let mut slot = slot.try_borrow_mut().ok()?;
        if matches!(*slot, Slot::Untried) {
            *slot = Gpu::start().map_or(Slot::Off, |g| Slot::Ready(Box::new(g)));
        }
        let Slot::Ready(g) = &mut *slot else { return None };
        let r = f(g);
        if g.failed {
            let n = RESTARTED.with(|c| c.replace(c.get() + 1)) + 1;
            eprintln!("media-overlay: restarting the GPU renderer ({n} of {RESTARTS})");
            *slot = if n <= RESTARTS { Slot::Untried } else { Slot::Off };
        }
        Some(r)
    })
}

/// Whether drawing happens on the GPU (starting it if it hasn't been).
pub fn active() -> bool {
    with(|_| ()).is_some()
}

impl Gpu {
    fn start() -> Option<Gpu> {
        if matches!(std::env::var("MO_RENDERER").as_deref(), Ok("cpu") | Ok("raster")) {
            return None;
        }
        let renderer = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("media-overlay: no GPU renderer ({e}); drawing on the CPU");
                return None;
            }
        };
        // Without GTK (drawing to files) there is no one to share frames with.
        let display = gtk4::is_initialized_main_thread().then(gdk::Display::default).flatten();
        let output = display.map_or(Output::Pixels, |d| choose_output(&renderer, &d));
        if std::env::var_os("MO_DEBUG").is_some() || std::env::var_os("MO_FRAME_STATS").is_some() {
            let how = match &output {
                Output::Pixels => "read back as pixels".to_string(),
                Output::Dmabuf(m) => format!("shared as DMA-BUFs ({} layouts both sides take)", m.len()),
            };
            eprintln!("media-overlay: drawing with Vulkan on {}, overlay frames {how}", renderer.device_name());
        }
        Some(Gpu { renderer, output, failed: false })
    }

    /// One frame of a scene as a texture, or None when it didn't change (or couldn't be drawn).
    pub fn frame(&mut self, size: Size, scale: f64, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Option<gdk::Texture> {
        let presented = match self.renderer.frame(size, scale, &self.output, scene) {
            Ok(p) => p?,
            Err(e) if matches!(self.output, Output::Dmabuf(_)) && e.starts_with("DMA-BUF export") => {
                // The GPU can't make an image GTK takes after all: frames are read back instead.
                eprintln!("media-overlay: {e}; reading frames back instead");
                self.output = Output::Pixels;
                return None;
            }
            Err(e) => {
                eprintln!("media-overlay: GPU frame failed: {e}");
                self.failed = true;
                return None;
            }
        };
        match presented {
            Presented::Pixels(img) => Some(memory_texture(img)),
            Presented::Dmabuf(f) => {
                let display = gdk::Display::default()?;
                let builder = gdk::DmabufTextureBuilder::new()
                    .set_display(&display)
                    .set_width(f.width)
                    .set_height(f.height)
                    .set_fourcc(f.fourcc)
                    .set_modifier(f.modifier)
                    .set_premultiplied(true)
                    .set_n_planes(1)
                    .set_offset(0, f.offset as u32)
                    .set_stride(0, f.stride as u32);
                // GTK reads our own copy of the fd, which lives (with the image's hold on the renderer) until
                // GTK lets go of the texture, even if the renderer is restarted meanwhile.
                use std::os::fd::AsRawFd;
                let (fd, release) = (f.fd, f.release);
                let raw = fd.as_raw_fd();
                match unsafe { builder.set_fd(0, raw).build_with_release_func(move || drop((fd, release))) } {
                    Ok(t) => Some(t),
                    Err(e) => {
                        eprintln!("media-overlay: GTK can't take frames as DMA-BUFs ({e}); reading them back instead");
                        self.output = Output::Pixels;
                        None
                    }
                }
            }
        }
    }

    /// A scene's frame as pixels (for files: the shared renderer's next frame is drawn in full again).
    pub fn scene_image(&mut self, size: Size, scale: f64, scene: impl FnOnce(&mut dyn Compositor)) -> Option<Image> {
        match self.renderer.frame(size, scale, &Output::Pixels, |c| {
            scene(c);
            true
        }) {
            Ok(Some(Presented::Pixels(img))) => Some(img),
            Ok(_) => None,
            Err(e) => {
                eprintln!("media-overlay: GPU frame failed: {e}");
                None
            }
        }
    }

    /// `draw` on a transparent `width × height` point canvas at `scale`, as pixels.
    pub fn image(&mut self, width: f64, height: f64, scale: f64, draw: impl FnOnce(&mut dyn Canvas)) -> Option<Image> {
        match self.renderer.render_image(width, height, scale, draw) {
            Ok(img) => Some(img),
            Err(e) => {
                eprintln!("media-overlay: GPU drawing failed: {e}");
                self.failed = true;
                None
            }
        }
    }
}

/// Premultiplied RGBA pixels as a GTK texture.
pub fn memory_texture(img: Image) -> gdk::Texture {
    let (w, h) = (img.width, img.height);
    let bytes = std::sync::Arc::try_unwrap(img.pixels).unwrap_or_else(|p| p.as_ref().clone());
    gdk::MemoryTexture::new(w as i32, h as i32, gdk::MemoryFormat::R8g8b8a8Premultiplied, &glib::Bytes::from_owned(bytes), w as usize * 4).upcast()
}

/// DMA-BUF when GTK and the GPU agree on a layout for RGBA, else pixels.
fn choose_output(renderer: &Renderer, display: &gdk::Display) -> Output {
    if std::env::var("MO_DMABUF").as_deref() == Ok("0") {
        return Output::Pixels;
    }
    let formats = display.dmabuf_formats();
    let gtk: Vec<u64> = (0..formats.n_formats()).map(|i| formats.format(i)).filter(|(f, _)| *f == FOURCC_ABGR8888).map(|(_, m)| m).collect();
    let both: Vec<u64> = renderer.dmabuf_modifiers().into_iter().filter(|m| gtk.contains(m)).collect();
    if both.is_empty() {
        Output::Pixels
    } else {
        Output::Dmabuf(both)
    }
}
