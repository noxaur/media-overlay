//! Hosts the drawn panels (the menu bar card, the settings page) in GTK: overlay-raster draws the page into
//! a drawing area, and pointer events go back to it as `ViewEvent`s. The same job `CanvasView` does on macOS.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use gtk4::prelude::*;
use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef};
use overlay_draw::{Canvas, Response, View, ViewEvent};

use crate::menu;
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

/// A drawing area showing `content`, with pointer input wired to it.
pub struct ViewArea {
    pub widget: gtk4::DrawingArea,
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
        let widget = gtk4::DrawingArea::new();
        widget.set_size_request(size.width as i32, size.height as i32);
        widget.set_focusable(true);
        let area = Rc::new(ViewArea {
            widget,
            content,
            platform: Rc::downgrade(platform),
            input: RefCell::new(None),
            on_key: RefCell::new(None),
            popover: RefCell::new(None),
        });
        {
            let a = Rc::downgrade(&area);
            area.widget.set_draw_func(move |w, cr, width, height| {
                let Some(a) = a.upgrade() else { return };
                let dark = a.platform.upgrade().map(|p| p.prefers_dark()).unwrap_or(true);
                let scale = f64::from(w.scale_factor());
                crate::render::paint(cr, f64::from(width), f64::from(height), scale, |canvas| a.content.draw(canvas, dark));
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

    pub fn redraw(&self) {
        self.widget.queue_draw();
    }

    /// The pointer event goes to the content, then whatever it asks for happens. The content ran to completion
    /// before anything below, so no borrow is held while a menu is open.
    fn send(self: &Rc<Self>, e: ViewEvent) {
        let r = self.content.event(e);
        if r.redraw {
            self.widget.queue_draw();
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
