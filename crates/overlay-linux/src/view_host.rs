//! Hosts the drawn panels (the menu bar card, the settings page) on Wayland: overlay-gpu draws the page (with
//! the GPU's next batch, never waited for; see `gpu`), the widget shows the finished picture, and pointer
//! events go back to it as `ViewEvent`s. The same job `CanvasView` does on macOS.

use std::cell::{Cell, RefCell};
use std::rc::{Rc, Weak};

use overlay_core::geom::{pt, Point, Size};
use overlay_core::platform::{with_input, InputRef};
use overlay_draw::{Canvas, ViewEvent};
use smithay_client_toolkit::seat::{keyboard::Keysym, pointer::PointerEventKind as Kind};

use crate::layer_shell::{Event, OwnedWindow};
use crate::menu;
use crate::platform::LinuxPlatform;

pub use overlay_draw::compose::{ContentRef, ViewContent, ViewOf};

type KeyHandler = Box<dyn Fn(&Keysym) -> bool>;

/// A widget showing `content`, with pointer input wired to it.
pub(crate) struct ViewArea {
    widget: OwnedWindow,
    /// What the renderer draws it under.
    id: Cell<&'static str>,
    content: ContentRef,
    platform: Weak<LinuxPlatform>,
    /// Where "show the record's context menu" requests go (the dropdown card only).
    input: RefCell<Option<InputRef>>,
    /// Called with a key press the content didn't take (Escape closes the settings page).
    on_key: RefCell<Option<KeyHandler>>,
    popover: RefCell<Option<Rc<menu::Popup>>>,
}

impl ViewArea {
    pub fn new(platform: &Rc<LinuxPlatform>, content: ContentRef, widget: OwnedWindow) -> Rc<ViewArea> {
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
        install_input(&area);
        area
    }

    pub fn set_input(&self, input: InputRef) {
        *self.input.borrow_mut() = Some(input);
    }

    pub fn set_on_key(&self, f: impl Fn(&Keysym) -> bool + 'static) {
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
        if r.close {
            self.widget.set_visible(false);
        } else if let Some(size) = r.resize {
            self.widget.set_default_size(size.width as i32, size.height as i32);
        }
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
        menu::replace(&self.popover, &self.widget, &entries, at, || {});
    }
}

fn install_input(area: &Rc<ViewArea>) {
    let weak = Rc::downgrade(area);
    let dragging = Cell::new(false);
    area.widget.on_event(move |event| {
        let Some(a) = weak.upgrade() else { return };
        match event {
            Event::Scale => a.redraw(),
            Event::Cancel => {
                menu::close(&a.popover);
                if dragging.replace(false) {
                    a.send(ViewEvent::Cancel)
                }
            }
            Event::Key(sym) => {
                let input = a.input.borrow().clone();
                if let Some(k) = crate::surface::key(sym) {
                    if with_input(&input, |h| h.key(k)).unwrap_or(false) {
                        return;
                    }
                }
                if let Some(f) = a.on_key.borrow().as_ref() {
                    f(&sym);
                }
            }
            Event::Pointer(e, ..) => {
                let p = pt(e.position.0, e.position.1);
                match e.kind {
                    Kind::Press { button: 0x110, .. } => {
                        dragging.set(true);
                        a.send(ViewEvent::Down(p))
                    }
                    Kind::Release { button: 0x110, .. } if dragging.replace(false) => a.send(ViewEvent::Up(p)),
                    Kind::Motion { .. } if dragging.get() => a.send(ViewEvent::Drag(p)),
                    Kind::Motion { .. } | Kind::Enter { .. } => a.send(ViewEvent::Hover(Some(p))),
                    Kind::Leave { .. } => a.send(ViewEvent::Hover(None)),
                    _ => {}
                }
            }
            _ => {}
        }
    });
}

impl crate::gpu::GpuView for ViewArea {
    fn frame(&self) -> Option<(Size, f64)> {
        self.widget.is_visible().then(|| (self.content.size(), self.widget.scale()))
    }

    fn draw(&self, canvas: &mut dyn Canvas) {
        let dark = self.platform.upgrade().map(|p| p.prefers_dark()).unwrap_or(true);
        self.content.draw(canvas, dark);
    }

    fn show(&self, img: overlay_draw::Image) {
        self.widget.show_picture(Rc::new(overlay_gpu::Presented::Pixels(img)));
    }
}
