//! Hosts the drawn panels (the menu bar card, the settings page) in GTK: overlay-gpu draws the page (with
//! the GPU's next batch, never waited for; see `gpu`), the widget shows the finished picture, and pointer
//! events go back to it as `ViewEvent`s. The same job `CanvasView` does on macOS.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef};
use overlay_draw::{Canvas, Response, View, ViewEvent};

use crate::menu;
use crate::scene::SceneWidget;
use crate::platform::LinuxPlatform;

/// What a hosted view draws and how it reacts. Takes `&self`: implementors keep their state in cells,
/// because a redraw can arrive while an event is being handled.
pub trait ViewContent {
    fn size(&self) -> Size;
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool);
    fn event(&self, _e: ViewEvent) -> Response {
        Response::default()
    }
}

pub type ContentRef = Rc<dyn ViewContent>;

/// Hosts any `overlay_draw::View` as content.
pub struct ViewOf<V: View>(pub RefCell<V>);

impl<V: View> ViewOf<V> {
    pub fn new(v: V) -> Rc<ViewOf<V>> {
        Rc::new(ViewOf(RefCell::new(v)))
    }
}

impl<V: View> ViewContent for ViewOf<V> {
    fn size(&self) -> Size {
        self.0.borrow().size()
    }
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        // Skipped (not panicked) when a draw arrives from inside an event.
        if let Ok(mut v) = self.0.try_borrow_mut() {
            v.draw(canvas, dark)
        }
    }
    fn event(&self, e: ViewEvent) -> Response {
        self.0.try_borrow_mut().map(|mut v| v.event(e)).unwrap_or_default()
    }
}

/// A widget showing `content`, with pointer input wired to it.
pub struct ViewArea {
    pub widget: SceneWidget,
    /// What the renderer draws it under.
    id: Cell<&'static str>,
    content: ContentRef,
    platform: Weak<LinuxPlatform>,
    /// Where "show the record's context menu" requests go (the dropdown card only).
    input: RefCell<Option<InputRef>>,
    /// Called with a key press the content didn't take (Escape closes the settings page).
    on_key: RefCell<Option<Box<dyn Fn(&gtk4::gdk::Key) -> bool>>>,
    popover: RefCell<Option<gtk4::Popover>>,
}

impl ViewArea {
    pub fn new(platform: &Rc<LinuxPlatform>, content: ContentRef) -> Rc<ViewArea> {
        let size = content.size();
        let widget = SceneWidget::new(size.width as i32, size.height as i32);
        widget.set_focusable(true);
        let area = Rc::new(ViewArea {
            widget,
            id: Cell::new(""),
            content,
            platform: Rc::downgrade(platform),
            input: RefCell::new(None),
            on_key: RefCell::new(None),
            popover: RefCell::new(None),
        });
        let view: Rc<dyn crate::gpu::GpuView> = area.clone();
        area.id.set(crate::gpu::register(Rc::downgrade(&view)));
        // Drawn once it is on screen, and again when the screen's density changes.
        {
            let a = Rc::downgrade(&area);
            area.widget.connect_map(move |_| {
                if let Some(a) = a.upgrade() {
                    a.redraw();
                }
            });
            let a = Rc::downgrade(&area);
            area.widget.connect_scale_factor_notify(move |_| {
                if let Some(a) = a.upgrade() {
                    a.redraw();
                }
            });
        }
        install_input(&area);
        area
    }

    pub fn set_input(&self, input: InputRef) {
        *self.input.borrow_mut() = Some(input);
    }

    pub fn set_on_key(&self, f: impl Fn(&gtk4::gdk::Key) -> bool + 'static) {
        *self.on_key.borrow_mut() = Some(Box::new(f));
    }

    /// Draws the page again, with the GPU's next batch.
    pub fn redraw(&self) {
        crate::gpu::request(self.id.get());
    }

    /// The pointer event goes to the content, then whatever it asks for happens. The content ran to completion
    /// before anything below, so no borrow is held while a menu is open.
    fn send(self: &Rc<Self>, e: ViewEvent) {
        let r = self.content.event(e);
        if r.redraw {
            self.redraw();
        }
        if let Some((entries, at)) = r.menu {
            self.popup(entries, at);
        }
        if let Some(at) = r.context_menu_at {
            let input = self.input.borrow().clone();
            if let Some(entries) = with_input(&input, |h| h.context_menu()) {
                self.popup(entries, at);
            }
        }
    }

    fn popup(self: &Rc<Self>, entries: Vec<overlay_core::platform::MenuEntry>, at: Point) {
        if entries.is_empty() {
            return;
        }
        if let Some(old) = self.popover.borrow_mut().take() {
            old.unparent();
        }
        let pop = menu::popup(&self.widget, &entries, at, || {});
        *self.popover.borrow_mut() = Some(pop);
    }
}

fn install_input(area: &Rc<ViewArea>) {
    let drag = gtk4::GestureDrag::new();
    drag.set_button(1);
    let start = Rc::new(Cell::new(pt(0.0, 0.0)));
    {
        let (a, start) = (Rc::downgrade(area), start.clone());
        drag.connect_drag_begin(move |_, x, y| {
            if let Some(a) = a.upgrade() {
                start.set(pt(x, y));
                a.send(ViewEvent::Down(pt(x, y)));
            }
        });
    }
    {
        let (a, start) = (Rc::downgrade(area), start.clone());
        drag.connect_drag_update(move |_, dx, dy| {
            if let Some(a) = a.upgrade() {
                let s = start.get();
                a.send(ViewEvent::Drag(pt(s.x + dx, s.y + dy)));
            }
        });
    }
    {
        let (a, start) = (Rc::downgrade(area), start.clone());
        drag.connect_drag_end(move |_, dx, dy| {
            if let Some(a) = a.upgrade() {
                let s = start.get();
                a.send(ViewEvent::Up(pt(s.x + dx, s.y + dy)));
            }
        });
    }
    area.widget.add_controller(drag);

    let motion = gtk4::EventControllerMotion::new();
    {
        let a = Rc::downgrade(area);
        motion.connect_motion(move |_, x, y| {
            if let Some(a) = a.upgrade() {
                a.send(ViewEvent::Hover(Some(pt(x, y))));
            }
        });
    }
    {
        let a = Rc::downgrade(area);
        motion.connect_leave(move |_| {
            if let Some(a) = a.upgrade() {
                a.send(ViewEvent::Hover(None));
            }
        });
    }
    area.widget.add_controller(motion);

    let keys = gtk4::EventControllerKey::new();
    {
        let a = Rc::downgrade(area);
        keys.connect_key_pressed(move |_, keyval, _, _| {
            let Some(a) = a.upgrade() else { return glib::Propagation::Proceed };
            // The card's keys are the record's (space plays, arrows skip): the core takes them first.
            let input = a.input.borrow().clone();
            if let Some(k) = crate::surface::key(keyval) {
                if with_input(&input, |h| h.key(k)).unwrap_or(false) {
                    return glib::Propagation::Stop;
                }
            }
            let taken = a.on_key.borrow().as_ref().is_some_and(|f| f(&keyval));
            if taken {
                glib::Propagation::Stop
            } else {
                glib::Propagation::Proceed
            }
        });
    }
    area.widget.add_controller(keys);
}

impl crate::gpu::GpuView for ViewArea {
    fn frame(&self) -> Option<(Size, f64)> {
        self.widget.is_mapped().then(|| (self.content.size(), f64::from(self.widget.scale_factor())))
    }

    fn draw(&self, canvas: &mut dyn Canvas) {
        let dark = self.platform.upgrade().map(|p| p.prefers_dark()).unwrap_or(true);
        self.content.draw(canvas, dark);
    }

    fn show(&self, img: overlay_draw::Image) {
        let scale = img.width as f64 / self.content.size().width.ceil().max(1.0);
        self.widget.show_texture(&crate::gpu::memory_texture(img), scale);
    }
}
