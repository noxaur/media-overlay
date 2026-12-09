//! The record's home in the tray: a StatusNotifierItem whose icon is the spinning record, drawn by the app.
//! Left click drops the record out of the bar, right click shows the core's menu (dbusmenu).

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::time::Duration;

use overlay_core::geom::{pt, Point};
use overlay_core::platform::{Action, MenuEntry, MenuKind, Platform, StatusAreaItem};

use crate::mainloop;
use crate::platform::LinuxPlatform;
use crate::tray::{Callbacks, MenuRow, Tray};

/// The pixmap's side. The host scales it to its slot.
const ICON_PIXELS: i32 = 64;
/// The icon is redrawn this often (seconds): a few times a second is enough for a slowly turning record.
const ICON_PERIOD: f64 = 0.2;

pub(crate) struct TrayItem {
    platform: Weak<LinuxPlatform>,
    tray: Tray,
    on_click: RefCell<Option<Rc<dyn Fn()>>>,
    on_context_menu: RefCell<Option<MenuProvider>>,
    actions: RefCell<HashMap<i32, Action>>,
    highlighted: Cell<bool>,
    /// Where the icon was last clicked. Wayland can't tell us where the bar put it, so before the first
    /// click this is a guess: the top-right of the focused monitor, where Omarchy and Waybar keep the tray.
    clicked_at: Cell<Option<Point>>,
    last_icon: Cell<f64>,
    /// What the renderer draws the icon under.
    gpu_id: Cell<&'static str>,
}

type MenuProvider = Rc<dyn Fn() -> Vec<MenuEntry>>;

/// What the controller holds; dropping it takes the icon out of the tray.
pub(crate) struct TrayHandle(pub Rc<TrayItem>);

impl TrayItem {
    pub fn new(platform: Weak<LinuxPlatform>) -> Option<Rc<TrayItem>> {
        // The callbacks need the item, which needs the tray, which needs the callbacks.
        let slot: Rc<RefCell<Weak<TrayItem>>> = Rc::new(RefCell::new(Weak::new()));
        let with = |slot: &Rc<RefCell<Weak<TrayItem>>>| {
            let slot = slot.clone();
            move || slot.borrow().upgrade()
        };
        let (a, s, m, c, h) = (with(&slot), with(&slot), with(&slot), with(&slot), with(&slot));
        let tray = Tray::new(
            "media-overlay",
            "Media Overlay",
            Callbacks {
                activate: Box::new(move |x, y| {
                    if let Some(i) = a() {
                        i.activated(x, y);
                    }
                }),
                secondary_activate: Box::new(move |_, _| {
                    if let Some(i) = s() {
                        i.click();
                    }
                }),
                scroll: Box::new(|_, _| {}),
                menu_about_to_show: Box::new(move || {
                    if let Some(i) = m() {
                        i.refresh_menu();
                    }
                }),
                // Later, not inside the D-Bus dispatch: an action may take the record out of the tray and free it.
                menu_clicked: Box::new(move |id| {
                    if let Some(i) = c() {
                        let run = i.actions.borrow().get(&id).cloned();
                        if let Some(run) = run {
                            mainloop::after(Duration::ZERO, move || run());
                        }
                    }
                }),
                host_changed: Box::new(move |present| {
                    if present {
                        if let Some(i) = h() {
                            i.last_icon.set(-1.0);
                        }
                    }
                }),
            },
        )?;
        let item = Rc::new(TrayItem {
            platform,
            tray,
            on_click: RefCell::new(None),
            on_context_menu: RefCell::new(None),
            actions: RefCell::new(HashMap::new()),
            highlighted: Cell::new(false),
            clicked_at: Cell::new(None),
            last_icon: Cell::new(-1.0),
            gpu_id: Cell::new(""),
        });
        *slot.borrow_mut() = Rc::downgrade(&item);
        let view: Rc<dyn crate::gpu::GpuView> = item.clone();
        item.gpu_id.set(crate::gpu::register(Rc::downgrade(&view)));
        Some(item)
    }

    fn click(&self) {
        // Later: the click may take the record out of the tray and free this item.
        let f = self.on_click.borrow().clone();
        if let Some(f) = f {
            mainloop::after(Duration::ZERO, move || f());
        }
    }

    fn activated(&self, x: i32, y: i32) {
        if let Some(p) = self.platform.upgrade() {
            // The host's coordinates are usually 0, 0 (Quickshell, Waybar); the pointer is on the icon right now.
            if x != 0 || y != 0 {
                self.clicked_at.set(Some(p.screen_space().to_core(pt(f64::from(x), f64::from(y)))));
            } else if p.tracks_pointer_globally() {
                let mut at = p.mouse_location();
                // Centre it on the bar, whatever height the click landed at.
                if let Some(d) = p.display_at(at) {
                    if let Some(bar) = d.menu_bar_bottom {
                        at.y = bar + (d.frame.max_y() - bar) / 2.0;
                    }
                }
                self.clicked_at.set(Some(at));
            }
        }
        self.click();
    }

    // MARK: menu

    fn refresh_menu(&self) {
        let provider = self.on_context_menu.borrow().clone();
        let entries = provider.map(|f| f()).unwrap_or_default();
        let mut actions = HashMap::new();
        let mut rows = Vec::with_capacity(entries.len());
        let mut separators = 0;
        for (i, e) in entries.iter().enumerate() {
            let id = i as i32 + 1;
            rows.push(match &e.kind {
                MenuKind::Separator => {
                    separators += 1;
                    MenuRow::separator(separators)
                }
                MenuKind::Label => MenuRow { id, label: e.title.clone(), enabled: false, toggle: None, separator: false },
                MenuKind::Action(run) => {
                    actions.insert(id, run.clone());
                    MenuRow { id, label: e.title.clone(), enabled: true, toggle: e.checked.then_some(true), separator: false }
                }
            });
        }
        *self.actions.borrow_mut() = actions;
        self.tray.set_menu(rows);
    }

    // MARK: icon

    /// Called every frame by the platform; redraws the icon a few times a second.
    pub fn frame(&self, now: f64) {
        let last = self.last_icon.get();
        if last >= 0.0 && now - last < ICON_PERIOD {
            return;
        }
        self.last_icon.set(now);
        let Some(platform) = self.platform.upgrade() else { return };
        let Some(content) = platform.tray_content() else { return };
        let (title, body) = content.tooltip();
        self.tray.set_tooltip(&title, &body);

        // Drawn with the GPU's next batch, and handed to the tray once it is done.
        crate::gpu::request(self.gpu_id.get());
    }
}

/// The icon keeps its own proportions, centred in a square of `ICON_PIXELS`; the host scales the square.
impl crate::gpu::GpuView for TrayItem {
    fn frame(&self) -> Option<(overlay_core::geom::Size, f64)> {
        let size = self.platform.upgrade()?.tray_content()?.size();
        let s = f64::from(ICON_PIXELS) / size.width.max(size.height).max(1.0);
        let side = f64::from(ICON_PIXELS) / s;
        Some((overlay_core::geom::Size::new(side, side), s))
    }

    fn draw(&self, c: &mut dyn overlay_draw::Canvas) {
        let Some(platform) = self.platform.upgrade() else { return };
        let Some(content) = platform.tray_content() else { return };
        let size = content.size();
        let dark = platform.prefers_dark();
        c.translate((size.width.max(size.height) - size.width) / 2.0, (size.width.max(size.height) - size.height) / 2.0);
        content.draw(c, dark);
    }

    fn show(&self, img: overlay_draw::Image) {
        if img.width != ICON_PIXELS as u32 || img.height != ICON_PIXELS as u32 {
            return;
        }
        // Cairo's ARGB32 layout, which is what the tray takes.
        self.tray.set_icon(ICON_PIXELS, ICON_PIXELS, ICON_PIXELS * 4, &crate::render::argb32(&img));
    }
}

impl StatusAreaItem for TrayHandle {
    fn anchor(&self) -> Option<Point> {
        let item = &self.0;
        if let Some(p) = item.clicked_at.get() {
            return Some(p);
        }
        let d = item.platform.upgrade()?.main_display()?;
        Some(match d.menu_bar_bottom {
            // No bar geometry either: the top-right corner of the usable area.
            None => pt(d.visible_frame.max_x() - 140.0, d.visible_frame.max_y() - 1.0),
            Some(bar) => pt(d.frame.max_x() - 140.0, bar + (d.frame.max_y() - bar) / 2.0),
        })
    }

    fn is_highlighted(&self) -> bool {
        self.0.highlighted.get()
    }

    fn set_highlighted(&self, on: bool) {
        self.0.highlighted.set(on);
    }

    fn set_on_click(&self, f: Box<dyn Fn()>) {
        *self.0.on_click.borrow_mut() = Some(Rc::from(f));
    }

    fn set_on_context_menu(&self, f: Box<dyn Fn() -> Vec<MenuEntry>>) {
        // Not asked for entries here: the controller may be mid-setup. The host asks when it shows the menu.
        *self.0.on_context_menu.borrow_mut() = Some(Rc::from(f));
    }
}
