//! Everything on Linux is drawn by overlay-gpu (Vulkan), through one renderer shared by the overlay, the
//! panels and the tray icon. The overlay's frames stay in GPU memory and reach GTK as DMA-BUFs where both
//! sides can (no copy), else as pixels; the panels and the icon are read back as pixels (they are small,
//! and the tray protocol wants pixels anyway).
//!
//! Nothing waits for the GPU. Each frame the overlay's scene and every view that asked to be drawn (the
//! card, the settings page, the tray icon: a `GpuView`) go to the GPU as one batch, and the main loop
//! moves on. While a batch is on the GPU, `poll` looks in every couple of milliseconds and hands each
//! finished picture over: the overlay's to its window, a view's to the view. What changes while the GPU
//! is busy is drawn by the next batch.
//!
//! It is the only renderer: when there is no usable Vulkan GPU, `with` gives nothing and nothing is drawn
//! (the app checks first, with `active`, and plays in the terminal instead). `MO_DMABUF=0` forces the
//! overlay's read-back.

use std::cell::RefCell;
use std::rc::Rc;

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
    /// The frame on the GPU: what its picture is shown at, and whether it may still be shown.
    sent: Sent,
}

/// The overlay frame last sent to the GPU.
#[derive(Clone, Copy)]
struct Sent {
    /// Pixels per point, to show its picture at.
    scale: f64,
    /// The overlay's generation when it was sent (see `forget_overlay`).
    generation: u64,
}

enum Slot {
    Untried,
    Ready(Box<Gpu>),
    Off,
}

/// Times the renderer may be started again after failing before drawing stops for good.
const RESTARTS: u32 = 3;

thread_local! {
    static GPU: RefCell<Slot> = const { RefCell::new(Slot::Untried) };
    static RESTARTED: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Set when the renderer was started afresh: everything it kept is gone and is drawn again.
    static LOST: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static VIEWS: RefCell<Views> = RefCell::new(Views::default());
    /// Where the overlay's pictures go when they arrive between frames.
    static OVERLAY: RefCell<Option<ShowOverlay>> = const { RefCell::new(None) };
    static PUMP_QUEUED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static POLL_QUEUED: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static NEXT_VIEW: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// Bumped by `forget_overlay`: a picture of a frame sent in an earlier generation is never shown.
    static OVERLAY_GENERATION: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
    /// Set by `forget_overlay`: the next frame comes back as a picture even if it draws what the last one did.
    static RESHOW: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// The overlay's window let go of its picture (it was hidden): whatever is still on the GPU for it is thrown
/// away when it finishes, rather than shown in a window that has moved on, and the next frame is shown
/// whatever it draws, even the same picture as before.
pub fn forget_overlay() {
    OVERLAY_GENERATION.with(|g| g.set(g.get().wrapping_add(1)));
    RESHOW.with(|r| r.set(true));
}

fn overlay_generation() -> u64 {
    OVERLAY_GENERATION.with(|g| g.get())
}

/// Runs `f` with the shared renderer, starting it on first use. None when it can't draw (no GPU, or a draw
/// already under way on this thread).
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
            LOST.with(|l| l.set(n <= RESTARTS));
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
        let mut renderer = match Renderer::new() {
            Ok(r) => r,
            Err(e) => {
                eprintln!("media-overlay: no GPU renderer: {e}");
                return None;
            }
        };
        // Without GTK (drawing to files) there is no one to share frames with.
        let display = gtk4::is_initialized_main_thread().then(gdk::Display::default).flatten();
        if display.is_some() {
            renderer.record_dev_run();
        }
        let output = display.map_or(Output::Pixels, |d| choose_output(&renderer, &d));
        if std::env::var_os("MO_DEBUG").is_some() || std::env::var_os("MO_FRAME_STATS").is_some() {
            let how = match &output {
                Output::Pixels => "read back as pixels".to_string(),
                Output::Dmabuf(m) => format!("shared as DMA-BUFs ({} layouts both sides take)", m.len()),
            };
            eprintln!("media-overlay: drawing with Vulkan on {}, overlay frames {how}", renderer.device_name());
        }
        Some(Gpu { renderer, output, failed: false, sent: Sent { scale: 1.0, generation: overlay_generation() } })
    }

    /// Collects what the GPU finished, then sends the overlay's frame (when given) and `views` as one batch,
    /// without waiting. Returns the newest finished overlay picture (with its pixels per point), the views'
    /// finished pictures, whether the views were drawn (not when the GPU was busy), and whether a batch is
    /// on the GPU now.
    fn pump(&mut self, overlay: Option<Scene<'_>>, views: &[Waiting]) -> Pumped {
        let mut out = Pumped::default();
        if RESHOW.with(|r| r.replace(false)) {
            self.renderer.show_next_frame();
        }
        let shown = self.sent;
        let mut done = match self.renderer.collect(false) {
            Ok(d) => d,
            Err(e) => return self.fail(e, out),
        };
        out.overlay = self.take(shown);
        let mut batch = self.renderer.batch();
        let mut sent = None;
        if let Some(Scene { size, scale, display_scale, draw }) = overlay {
            batch.set_dmabuf_scale(display_scale);
            match batch.frame(size, scale, &self.output, draw) {
                Ok(true) => sent = Some(scale),
                Ok(false) => {}
                Err(e) => {
                    drop(batch);
                    return self.fail(e, out);
                }
            }
        }
        out.drew_views = batch.drawing();
        for (id, view, size, scale) in views {
            batch.set_scale(*scale);
            let spec = overlay_draw::LayerSpec::new(id, overlay_core::geom::Rect::new(0.0, 0.0, size.width, size.height));
            batch.layer(&spec, &mut |c| view.draw(c));
        }
        if let Err(e) = batch.submit() {
            return self.fail(e, out);
        }
        if let Some(scale) = sent {
            self.sent = Sent { scale, generation: overlay_generation() };
        }
        match self.renderer.collect(false) {
            Ok(d) => done.extend(d),
            Err(e) => return self.fail(e, out),
        }
        if out.overlay.is_none() {
            out.overlay = self.take(self.sent);
        }
        out.views = done;
        out.busy = self.renderer.busy();
        out
    }

    fn fail(&mut self, e: String, out: Pumped) -> Pumped {
        if matches!(self.output, Output::Dmabuf(_)) && e.starts_with("DMA-BUF export") {
            // The GPU can't make an image GTK takes after all: frames are read back instead.
            eprintln!("media-overlay: {e}; reading frames back instead");
            self.output = Output::Pixels;
        } else {
            eprintln!("media-overlay: GPU frame failed: {e}");
            self.failed = true;
        }
        out
    }

    /// The picture of the frame on the GPU, if it has finished, with its pixels per point.
    pub fn finished(&mut self) -> Option<Picture> {
        self.take(self.sent)
    }

    /// The finished picture of the frame `sent`, unless the overlay forgot it meanwhile (it is dropped then).
    fn take(&mut self, sent: Sent) -> Option<Picture> {
        let presented = match self.renderer.presented(false) {
            Ok(p) => p?,
            Err(e) => {
                eprintln!("media-overlay: GPU frame failed: {e}");
                self.failed = true;
                return None;
            }
        };
        // The window let go of the overlay since this was sent: dropped (and its output image freed) unseen.
        if sent.generation != overlay_generation() {
            return None;
        }
        let (texture, origin) = match presented {
            Presented::Pixels(img) => (memory_texture(img), (0, 0)),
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
                    Ok(t) => (t, (f.region.x, f.region.y)),
                    Err(e) => {
                        eprintln!("media-overlay: GTK can't take frames as DMA-BUFs ({e}); reading them back instead");
                        self.output = Output::Pixels;
                        return None;
                    }
                }
            }
        };
        Some(Picture { texture, origin, scale: sent.scale })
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
    let bytes = std::sync::Arc::unwrap_or_clone(img.pixels).into_owned();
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

/// Something outside the overlay the renderer draws: a panel's page, the tray icon.
pub trait GpuView {
    /// Points wide and high, and pixels per point, to draw it at; None while it isn't shown.
    fn frame(&self) -> Option<(Size, f64)>;
    /// Draws it, from its top left.
    fn draw(&self, canvas: &mut dyn Canvas);
    /// Shows a finished picture of it.
    fn show(&self, img: Image);
}

/// The texture and its position travel together, even across asynchronous delivery.
pub struct Picture {
    pub texture: gdk::Texture,
    pub origin: (u32, u32),
    pub scale: f64,
}

type ShowOverlay = Box<dyn Fn(&Picture)>;

/// The overlay's scene, handing its layers to a compositor (false when it couldn't draw).
struct Scene<'a> {
    size: Size,
    scale: f64,
    display_scale: f64,
    draw: &'a mut dyn FnMut(&mut dyn Compositor) -> bool,
}

#[derive(Default)]
struct Pumped {
    overlay: Option<Picture>,
    views: Vec<overlay_gpu::DrawnLayer>,
    drew_views: bool,
    busy: bool,
}

/// The views that draw through the renderer, and which of them asked to be drawn.
#[derive(Default)]
struct Views {
    by_id: std::collections::HashMap<&'static str, std::rc::Weak<dyn GpuView>>,
    dirty: Vec<&'static str>,
}

/// How often a batch on the GPU is looked in on.
const POLL: std::time::Duration = std::time::Duration::from_millis(2);

/// Gives a view a name to draw under; it is drawn whenever it calls `request`.
pub fn register(view: std::rc::Weak<dyn GpuView>) -> &'static str {
    let n = NEXT_VIEW.with(|c| c.replace(c.get() + 1));
    // One name per view made, for the life of the app: there are a handful.
    let id: &'static str = Box::leak(format!("view-{n}").into_boxed_str());
    VIEWS.with(|v| v.borrow_mut().by_id.insert(id, view));
    id
}

/// Asks for the view called `id` to be drawn: with the overlay's next frame, or as soon as the main loop is
/// free, whichever comes first.
pub fn request(id: &'static str) {
    VIEWS.with(|v| {
        let mut v = v.borrow_mut();
        if !v.dirty.contains(&id) {
            v.dirty.push(id);
        }
    });
    queue_pump();
}

/// Draws the waiting views as soon as the main loop is free, unless that is already queued.
fn queue_pump() {
    if !PUMP_QUEUED.with(|q| q.replace(true)) {
        glib::idle_add_local_once(|| {
            PUMP_QUEUED.with(|q| q.set(false));
            pump(None);
        });
    }
}

/// Where the overlay's pictures go when they arrive between frames.
pub fn set_overlay(show: impl Fn(&Picture) + 'static) {
    OVERLAY.with(|o| *o.borrow_mut() = Some(Box::new(show)));
}

/// One frame of the overlay, with the views waiting to be drawn: sends it to the GPU without waiting and
/// returns the newest finished picture of the overlay (with its pixels per point), if there is one.
pub fn frame(size: Size, scale: f64, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Option<Picture> {
    zoomed_frame(size, scale, 1.0, scene)
}

pub(crate) fn zoomed_frame(size: Size, display_scale: f64, zoom: f64, scene: impl FnOnce(&mut dyn Compositor) -> bool) -> Option<Picture> {
    let mut scene = Some(scene);
    pump(Some(Scene {
        size, scale: display_scale * zoom, display_scale,
        draw: &mut |c| scene.take().is_some_and(|f| f(c)),
    }))
}

/// A view to draw now: its name, itself, and its size and pixels per point.
type Waiting = (&'static str, Rc<dyn GpuView>, Size, f64);

impl Views {
    /// The views that asked to be drawn and are on screen. One that is gone, or isn't shown (or has no size)
    /// is struck off: nothing would show its picture, and keeping it waiting would keep the pump running
    /// for ever. A view asks again when it is shown.
    fn waiting(&mut self) -> Vec<Waiting> {
        self.by_id.retain(|_, w| w.strong_count() > 0);
        let mut out = Vec::new();
        let by_id = &self.by_id;
        self.dirty.retain(|id| {
            let Some(view) = by_id.get(id).and_then(|w| w.upgrade()) else { return false };
            match view.frame() {
                Some((size, scale)) if size.width > 0.0 && size.height > 0.0 => {
                    out.push((*id, view, size, scale));
                    true
                }
                _ => false,
            }
        });
        out
    }

    /// A readback may have been submitted before the panel resized or disappeared.
    fn shown(&self, id: &str, size: Size) -> Option<Rc<dyn GpuView>> {
        let view = self.by_id.get(id)?.upgrade()?;
        (view.frame()?.0 == size).then_some(view)
    }
}

fn waiting_views() -> Vec<Waiting> {
    VIEWS.with(|v| v.borrow_mut().waiting())
}

/// Collects what the GPU finished, then sends the overlay's frame (when given) and the waiting views as one
/// batch. The views' pictures are handed over here; the overlay's is returned when drawing a frame, and
/// otherwise shown through `set_overlay`.
fn pump(overlay: Option<Scene<'_>>) -> Option<Picture> {
    let framed = overlay.is_some();
    let views = waiting_views();
    let Some(out) = with(|g| g.pump(overlay, &views)) else {
        if LOST.with(|l| l.replace(false)) {
            VIEWS.with(|v| {
                let mut v = v.borrow_mut();
                v.dirty = v.by_id.keys().copied().collect();
            });
            glib::timeout_add_local_once(std::time::Duration::from_millis(100), || {
                pump(None);
            });
        }
        return None;
    };
    if out.drew_views {
        VIEWS.with(|v| v.borrow_mut().dirty.retain(|id| !views.iter().any(|w| w.0 == *id)));
    }
    deliver(out.views);
    if out.busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        queue_pump();
    }
    if framed {
        out.overlay
    } else {
        show_overlay(out.overlay);
        None
    }
}

/// Hands each view its picture, unless it was hidden while the GPU drew it: a hidden view keeps no picture,
/// so it never shows an old one when it comes back.
fn deliver(done: Vec<overlay_gpu::DrawnLayer>) {
    for d in done {
        let view = VIEWS.with(|v| v.borrow().shown(d.spec.id, d.spec.bounds.size()));
        if let (Some(view), Some(img)) = (view, d.image) {
            view.show(img);
        }
    }
}

fn show_overlay(picture: Option<Picture>) {
    if let Some(frame) = picture {
        OVERLAY.with(|o| {
            if let Some(show) = o.borrow().as_ref() {
                show(&frame);
            }
        });
    }
}

fn schedule_poll() {
    if !POLL_QUEUED.with(|q| q.replace(true)) {
        glib::timeout_add_local_once(POLL, poll);
    }
}

fn poll() {
    POLL_QUEUED.with(|q| q.set(false));
    let Some((overlay, views, busy)) = with(|g| {
        let views = g.renderer.collect(false);
        let overlay = g.finished();
        match views {
            Ok(v) => (overlay, v, g.renderer.busy()),
            Err(e) => {
                let out = g.fail(e, Pumped::default());
                (overlay, out.views, false)
            }
        }
    }) else {
        return;
    };
    deliver(views);
    show_overlay(overlay);
    if busy {
        schedule_poll();
    } else if VIEWS.with(|v| !v.borrow().dirty.is_empty()) {
        pump(None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    struct FakeView {
        on_screen: Cell<bool>,
        shown: Cell<u32>,
    }

    impl GpuView for FakeView {
        fn frame(&self) -> Option<(Size, f64)> {
            self.on_screen.get().then_some((Size::new(10.0, 10.0), 2.0))
        }
        fn draw(&self, _: &mut dyn Canvas) {}
        fn show(&self, _: Image) {
            self.shown.set(self.shown.get() + 1);
        }
    }

    fn view(on_screen: bool) -> Rc<dyn GpuView> {
        Rc::new(FakeView { on_screen: Cell::new(on_screen), shown: Cell::new(0) })
    }

    #[test]
    fn hidden_and_dropped_views_stop_waiting() {
        let (up, hidden, gone) = (view(true), view(false), view(true));
        let mut views = Views::default();
        for (id, v) in [("up", &up), ("hidden", &hidden), ("gone", &gone)] {
            views.by_id.insert(id, Rc::downgrade(v));
            views.dirty.push(id);
        }
        drop(gone);
        let waiting: Vec<&str> = views.waiting().iter().map(|w| w.0).collect();
        assert_eq!(waiting, ["up"]);
        // Only the view on screen is still waiting: the pump has nothing to come back for once it is drawn.
        assert_eq!(views.dirty, ["up"]);
        assert!(!views.by_id.contains_key("gone"));
    }

    #[test]
    fn only_views_on_screen_are_handed_pictures() {
        let (up, hidden) = (view(true), view(false));
        let mut views = Views::default();
        views.by_id.insert("up", Rc::downgrade(&up));
        views.by_id.insert("hidden", Rc::downgrade(&hidden));
        let size = Size::new(10.0, 10.0);
        assert!(views.shown("up", size).is_some());
        assert!(views.shown("up", Size::new(20.0, 10.0)).is_none());
        assert!(views.shown("hidden", size).is_none());
        assert!(views.shown("never", size).is_none());
    }
}
