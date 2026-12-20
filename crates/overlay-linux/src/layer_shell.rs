//! Native wlr-layer-shell windows. Geometry and content survive output changes,
//! while each mapping has its own configure handshake and frame callbacks.
use crate::{
    platform::LinuxPlatform,
    region,
    runtime::{client, Client},
    scene::Scene,
};
use overlay_core::geom::Point;
use overlay_gpu::Presented;
pub use smithay_client_toolkit::shell::wlr_layer::{Anchor, KeyboardInteractivity as KeyboardMode, Layer};
use smithay_client_toolkit::{
    compositor::Region,
    seat::{
        keyboard::{Keysym, Modifiers},
        pointer::PointerEvent,
    },
    shell::{wlr_layer::LayerSurface, WaylandSurface},
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use wayland_client::protocol::{wl_shm::Format, wl_surface::WlSurface};
use wayland_protocols::wp::{
    fractional_scale::v1::client::wp_fractional_scale_v1::WpFractionalScaleV1, viewporter::client::wp_viewport::WpViewport,
};

pub(crate) enum Event {
    Pointer(PointerEvent, Modifiers, bool),
    Key(Keysym),
    Scale,
    Closed,
    Outputs,
    DropHover(bool),
    Cancel,
}
type Handler = Box<dyn Fn(Event)>;
type Tick = Rc<dyn Fn(i64) -> glib::ControlFlow>;
pub(crate) type OwnedWindow = Rc<Window>;
pub(crate) struct Window {
    c: Rc<Client>,
    namespace: &'static str,
    layer: Cell<Layer>,
    anchor: Cell<Anchor>,
    keyboard: Cell<KeyboardMode>,
    size: Cell<(i32, i32)>,
    margin: Cell<(i32, i32)>,
    monitor: RefCell<Option<String>>,
    scale: Cell<f64>,
    opacity: Cell<f64>,
    picture: RefCell<Option<Rc<Presented>>>,
    region: RefCell<Option<Vec<region::Cell>>>,
    mapping: RefCell<Option<Mapping>>,
    pub drop_input: RefCell<Option<overlay_core::platform::InputRef>>,
    handler: RefCell<Option<Handler>>,
    tick: RefCell<Option<Tick>>,
}
struct Mapping {
    scene: Rc<Scene>,
    viewport: WpViewport,
    fractional: Option<WpFractionalScaleV1>,
    layer: LayerSurface,
    configured: Cell<bool>,
    waiting: Cell<bool>,
}
impl Drop for Mapping {
    fn drop(&mut self) {
        if let Some(f) = self.fractional.take() {
            f.destroy()
        }
        self.viewport.destroy();
    }
}
impl Drop for Window {
    fn drop(&mut self) {
        self.mapping.take();
        self.c.flush();
    }
}
pub(crate) fn layer_window(namespace: &'static str, layer: Layer) -> OwnedWindow {
    let c = client();
    let w = Rc::new(Window {
        c: c.clone(),
        namespace,
        layer: Cell::new(layer),
        anchor: Cell::new(Anchor::empty()),
        keyboard: Cell::new(KeyboardMode::OnDemand),
        size: Cell::new((1, 1)),
        margin: Cell::default(),
        monitor: RefCell::default(),
        scale: Cell::new(1.),
        opacity: Cell::new(1.),
        picture: RefCell::default(),
        region: RefCell::default(),
        mapping: RefCell::default(),
        drop_input: RefCell::default(),
        handler: RefCell::default(),
        tick: RefCell::default(),
    });
    let mut windows = c.windows.borrow_mut();
    windows.retain(|w| w.strong_count() > 0);
    windows.push(Rc::downgrade(&w));
    w
}
impl Window {
    pub fn on_event(&self, f: impl Fn(Event) + 'static) {
        self.handler.replace(Some(Box::new(f)));
    }
    pub fn send(&self, e: Event) {
        if let Some(f) = self.handler.borrow().as_ref() {
            f(e)
        }
    }
    pub fn owns(&self, s: &WlSurface) -> bool {
        self.mapping.borrow().as_ref().is_some_and(|m| m.layer.wl_surface() == s)
    }
    pub fn layer(&self) -> Layer {
        self.layer.get()
    }
    pub fn set_layer(&self, l: Layer) {
        if self.layer.replace(l) != l {
            self.update(|m| m.layer.set_layer(l))
        }
    }
    pub fn set_anchor(&self, a: Anchor) {
        self.anchor.set(a)
    }
    pub fn set_keyboard_mode(&self, k: KeyboardMode) {
        self.keyboard.set(k)
    }
    pub fn scale(&self) -> f64 {
        self.scale.get()
    }
    pub fn change_scale(&self, s: f64) {
        if self.scale.replace(s) != s {
            self.send(Event::Scale)
        }
    }
    pub fn set_default_size(&self, w: i32, h: i32) {
        if self.size.replace((w, h)) == (w, h) {
            return;
        }
        self.update(|m| {
            m.layer.set_size(w as u32, h as u32);
            if m.configured.get() {
                m.viewport.set_destination(w, h)
            }
        });
        self.paint();
    }
    pub fn set_margin(&self, x: i32, y: i32) {
        if self.margin.replace((x, y)) != (x, y) {
            self.update(|m| m.layer.set_margin(y, 0, 0, x))
        }
    }
    pub fn set_monitor(&self, name: Option<String>) {
        if *self.monitor.borrow() != name {
            self.monitor.replace(name);
            if self.is_visible() {
                self.map()
            }
        }
    }
    pub fn monitor(&self) -> Option<String> {
        self.monitor.borrow().clone()
    }
    pub fn top_left(&self, screen: &crate::hyprland::HyprMonitor) -> (i32, i32) {
        if self.anchor.get().is_empty() {
            let f = screen.logical_frame();
            let (w, h) = self.size.get();
            ((f.width as i32 - w) / 2, (f.height as i32 - h) / 2)
        } else {
            self.margin.get()
        }
    }
    fn update(&self, f: impl FnOnce(&Mapping)) {
        if let Some(m) = self.mapping.borrow().as_ref() {
            f(m);
            m.layer.commit();
            self.c.flush()
        }
    }
    pub fn set_region(&self, cells: Vec<region::Cell>) {
        self.region.replace(Some(cells));
        self.update(|m| self.apply_region(m.layer.wl_surface()));
    }
    fn apply_region(&self, s: &WlSurface) {
        if let Some(cells) = self.region.borrow().as_ref() {
            let r = Region::new(&self.c.compositor).unwrap();
            for c in cells {
                r.add(c.x, c.y, c.width, c.height)
            }
            s.set_input_region(Some(r.wl_region()));
        }
    }
    pub fn is_visible(&self) -> bool {
        self.mapping.borrow().is_some()
    }
    pub fn set_visible(&self, v: bool) {
        if self.is_visible() == v {
            return;
        }
        if v {
            self.map()
        } else {
            self.mapping.take();
            self.picture.take();
            self.c.flush();
            self.send(Event::Cancel)
        }
    }
    fn map(&self) {
        let c = &self.c;
        self.mapping.take();
        let s = c.compositor.create_surface(&c.qh);
        let output = c
            .outputs
            .borrow()
            .iter()
            .find(|(_, m, _)| Some(&m.name) == self.monitor.borrow().as_ref())
            .map(|(o, _, _)| o.clone());
        let layer = c.shell.create_layer_surface(&c.qh, s.clone(), self.layer(), Some(self.namespace), output.as_ref());
        layer.set_exclusive_zone(-1);
        layer.set_keyboard_interactivity(self.keyboard.get());
        layer.set_anchor(self.anchor.get());
        let (x, y) = self.margin.get();
        layer.set_margin(y, 0, 0, x);
        let (w, h) = self.size.get();
        layer.set_size(w as u32, h as u32);
        self.apply_region(&s);
        let fractional = c.fractional.as_ref().map(|f| f.get_fractional_scale(&s, &c.qh, s.clone()));
        let viewport = c.viewport.get_viewport(&s, &c.qh, ());
        let scene = Scene::new(c, &s);
        layer.commit();
        self.mapping.replace(Some(Mapping {
            layer,
            scene,
            viewport,
            fractional,
            configured: Cell::new(false),
            waiting: Cell::new(false),
        }));
        c.flush();
    }
    pub fn configure(&self, (w, h): (u32, u32)) {
        self.update(|m| {
            if self.anchor.get() == Anchor::all() {
                self.size.set((w.max(1) as i32, h.max(1) as i32));
            }
            let (w, h) = self.size.get();
            m.viewport.set_destination(w.max(1), h.max(1));
            if !m.configured.replace(true) {
                let mut pool = self.c.pool.borrow_mut();
                let Ok((b, data)) = pool.create_buffer(1, 1, 4, Format::Argb8888) else { return };
                data.fill(0);
                let _ = b.attach_to(m.layer.wl_surface());
                m.layer.wl_surface().damage(0, 0, 1, 1);
                self.request_frame(m);
            }
        });
        self.paint();
    }
    pub fn set_opacity(&self, a: f64) {
        if self.opacity.replace(a) != a {
            self.paint()
        }
    }
    pub fn show_picture(&self, img: Rc<Presented>) {
        self.picture.replace(Some(img));
        self.paint()
    }
    pub fn move_picture_to(&self, other: &Window) {
        if let Some(p) = self.picture.take() {
            other.show_picture(p)
        }
        self.clear()
    }
    pub fn clear(&self) {
        self.picture.take();
        self.update(|m| {
            if m.configured.get() {
                m.scene.clear()
            }
        })
    }
    fn paint(&self) {
        if let Some(m) = self.mapping.borrow().as_ref().filter(|m| m.configured.get()) {
            if let Some(img) = self.picture.borrow().clone() {
                m.scene.show(&self.c, img, self.size.get(), self.opacity.get())
            }
        }
    }
    pub fn add_tick_callback(&self, f: impl Fn(i64) -> glib::ControlFlow + 'static) {
        self.tick.replace(Some(Rc::new(f)));
        self.update(|m| self.request_frame(m))
    }
    fn request_frame(&self, m: &Mapping) {
        if m.configured.get() && self.tick.borrow().is_some() && !m.waiting.replace(true) {
            let s = m.layer.wl_surface();
            s.frame(&self.c.qh, s.clone());
        }
    }
    pub fn tick(&self) {
        if let Some(m) = self.mapping.borrow().as_ref() {
            m.waiting.set(false)
        }
        let cb = self.tick.borrow().clone();
        if let Some(cb) = cb {
            let micros = {
                let outputs = self.c.outputs.borrow();
                outputs
                    .iter()
                    .find(|(_, m, _)| Some(&m.name) == self.monitor.borrow().as_ref())
                    .or(outputs.first())
                    .map_or(0, |o| o.2)
            };
            if cb(micros) == glib::ControlFlow::Break {
                self.tick.take();
            } else {
                self.update(|m| self.request_frame(m))
            }
        }
    }
}
pub(crate) fn place(
    platform: &LinuxPlatform,
    window: &Window,
    current: &RefCell<Option<String>>,
    top_left: Point,
    display_point: Point,
) {
    let space = platform.screen_space();
    let Some(mon) = space.monitor_containing(display_point) else {
        window.set_margin(top_left.x as i32, top_left.y as i32);
        return;
    };
    if current.borrow().as_deref() != Some(&mon.name) {
        current.replace(Some(mon.name.clone()));
        window.set_monitor(Some(mon.name.clone()));
    }
    let f = mon.logical_frame();
    window.set_margin((top_left.x - f.min_x()).round() as i32, (top_left.y - f.min_y()).round() as i32);
}
