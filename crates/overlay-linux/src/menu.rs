//! Context menus use the same renderer as the panels. A transparent layer
//! beneath the menu catches outside presses until the menu is dismissed.
use crate::{
    gpu,
    layer_shell::{layer_window, Anchor, Event, KeyboardMode, Layer, OwnedWindow},
};
use overlay_core::{
    geom::{pt, Point, Rect, Size},
    platform::{MenuEntry, MenuKind},
};
use overlay_draw::{canvas::fill, fit_text, Canvas, Color, Font, Path};
use smithay_client_toolkit::seat::{keyboard::Keysym, pointer::PointerEventKind as Kind};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
const WIDTH: i32 = 270;
const PAD: i32 = 6;
type Slot = RefCell<Option<Rc<Popup>>>;
pub(crate) struct Popup {
    window: OwnedWindow,
    catchers: Vec<OwnedWindow>,
    entries: Vec<MenuEntry>,
    height: i32,
    active: Cell<Option<usize>>,
    closed: Box<dyn Fn()>,
}
fn height(e: &MenuEntry) -> i32 {
    match e.kind {
        MenuKind::Separator => 9,
        MenuKind::Label => 25,
        _ => 31,
    }
}
pub(crate) fn close(slot: &Slot) {
    let old = slot.take();
    if let Some(p) = old {
        p.dismiss()
    }
}
pub(crate) fn replace(slot: &Slot, parent: &OwnedWindow, entries: &[MenuEntry], at: Point, closed: impl Fn() + 'static) {
    slot.take();
    let height = PAD * 2 + entries.iter().map(height).sum::<i32>();
    let window = layer_window("media-overlay-menu", Layer::Overlay);
    window.set_keyboard_mode(KeyboardMode::Exclusive);
    window.set_anchor(Anchor::TOP | Anchor::LEFT);
    window.set_default_size(WIDTH, height);
    let c = crate::runtime::client();
    let outputs = c.outputs.borrow();
    if let Some((_, screen, _)) = outputs.iter().find(|(_, m, _)| Some(&m.name) == parent.monitor().as_ref()).or(outputs.first())
    {
        let (x, y) = parent.top_left(screen);
        let f = screen.logical_frame();
        window.set_margin(
            (x + at.x as i32).clamp(0, (f.width as i32 - WIDTH).max(0)),
            (y + at.y as i32).clamp(0, (f.height as i32 - height).max(0)),
        );
    }
    let catchers = outputs
        .iter()
        .map(|(_, screen, _)| {
            let catcher = layer_window("media-overlay-menu-catcher", Layer::Overlay);
            catcher.set_anchor(Anchor::all());
            catcher.set_default_size(0, 0);
            catcher.set_keyboard_mode(KeyboardMode::None);
            catcher.set_monitor(Some(screen.name.clone()));
            catcher
        })
        .collect();
    window.set_monitor(parent.monitor());
    let p =
        Rc::new(Popup { window, catchers, entries: entries.to_vec(), height, active: Cell::default(), closed: Box::new(closed) });
    for catcher in &p.catchers {
        let weak = Rc::downgrade(&p);
        catcher.on_event(move |e| {
            if let Some(p) = weak.upgrade() {
                if matches!(e, Event::Closed) || matches!(e, Event::Pointer(ref ev, ..) if matches!(ev.kind, Kind::Press { .. }))
                {
                    p.dismiss()
                }
            }
        });
        catcher.set_visible(true);
    }
    let weak = Rc::downgrade(&p);
    p.window.on_event(move |e| {
        if let Some(p) = weak.upgrade() {
            p.event(e)
        }
    });
    let view: Rc<dyn gpu::GpuView> = p.clone();
    gpu::register_menu(Rc::downgrade(&view));
    p.window.set_visible(true);
    gpu::request("popup");
    slot.replace(Some(p));
}
impl Popup {
    fn dismiss(&self) {
        if self.window.is_visible() || self.catchers.iter().any(|c| c.is_visible()) {
            for c in &self.catchers {
                c.set_visible(false);
            }
            self.window.set_visible(false);
            (self.closed)();
        }
    }
    fn select(&self, i: Option<usize>) {
        if self.active.replace(i) != i {
            gpu::request("popup")
        }
    }
    fn activate(&self) {
        if let Some(i) = self.active.get() {
            self.dismiss();
            self.entries[i].activate()
        }
    }
    fn event(&self, e: Event) {
        match e {
            Event::Outputs | Event::Closed | Event::Key(Keysym::Escape) => self.dismiss(),
            Event::Scale => gpu::request("popup"),
            Event::Key(Keysym::Return | Keysym::space) => self.activate(),
            Event::Key(k @ (Keysym::Up | Keysym::Down)) => {
                let n = self.entries.len();
                let down = k == Keysym::Down;
                let start = self.active.get().unwrap_or(if down { n - 1 } else { 0 });
                self.select(
                    (1..=n)
                        .map(|i| if down { (start + i) % n } else { (start + n - i) % n })
                        .find(|&i| matches!(self.entries[i].kind, MenuKind::Action(_))),
                );
            }
            Event::Pointer(ev, ..) => {
                let mut y = PAD;
                let row = self.entries.iter().position(|entry| {
                    let top = y;
                    y += height(entry);
                    (top as f64..y as f64).contains(&ev.position.1) && matches!(entry.kind, MenuKind::Action(_))
                });
                self.select(if matches!(ev.kind, Kind::Leave { .. }) { None } else { row });
                if matches!(ev.kind, Kind::Press { button: 0x110, .. }) {
                    self.activate()
                }
            }
            _ => {}
        }
    }
}
impl gpu::GpuView for Popup {
    fn frame(&self) -> Option<(Size, f64)> {
        self.window.is_visible().then(|| (Size::new(WIDTH.into(), self.height.into()), self.window.scale()))
    }
    fn show(&self, img: overlay_draw::Image) {
        self.window.show_picture(Rc::new(overlay_gpu::Presented::Pixels(img)))
    }
    fn draw(&self, c: &mut dyn Canvas) {
        let w = WIDTH as f64;
        fill(c, &Path::rounded_rect(Rect::new(0., 0., w, self.height.into()), 12., true), Color::rgb(0.13, 0.14, 0.16));
        let mut y = PAD as f64;
        let dim = Color::rgb(0.68, 0.7, 0.74);
        let white = Color::rgb(0.97, 0.97, 0.97);
        for (i, e) in self.entries.iter().enumerate() {
            let h = height(e) as f64;
            let mid = y + h / 2.;
            if self.active.get() == Some(i) {
                fill(c, &Path::rounded_rect(Rect::new(5., y, w - 10., h), 7., true), Color::rgb(0.21, 0.34, 0.55));
            }
            if matches!(e.kind, MenuKind::Separator) {
                fill(c, &Path::rect(Rect::new(13., mid, w - 26., 1.)), Color::rgb(0.27, 0.28, 0.3));
            } else {
                let label = matches!(e.kind, MenuKind::Label);
                let font = Font::system(if label { 12. } else { 14. }, 500);
                let hint =
                    e.shortcut.as_deref().map(|s| if s == " " { "Space".into() } else { s.to_uppercase() }).unwrap_or_default();
                let right = w - 15. - c.measure_text(&hint, &font).width;
                let (title, f) = fit_text(c, &e.title, &font, right - 41., 0.9);
                c.draw_text(&title, &f, pt(29., mid + 5.), if label { dim } else { white });
                if e.checked {
                    c.draw_text("✓", &font, pt(11., mid + 5.), white)
                }
                if !hint.is_empty() {
                    c.draw_text(&hint, &font, pt(right, mid + 5.), dim)
                }
            }
            y += h;
        }
    }
}
