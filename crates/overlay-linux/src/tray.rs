//! The record's home in the tray: a StatusNotifierItem (the freedesktop/KDE tray protocol, with a dbusmenu menu)
//! whose icon is the spinning record, drawn by the app. Waybar, the Omarchy shell (Quickshell), KDE and most GNOME
//! tray extensions show these. Left click drops the record out of the bar, right click shows the core's menu.
//!
//! ksni serves the item on a D-Bus connection and thread of its own, and registers it with the
//! StatusNotifierWatcher whenever one is on the bus. What the host does comes back to the main loop over a
//! channel; what the item shows is pushed to ksni from the main loop.

use std::cell::{Cell, RefCell};
use std::future::Future;
use std::rc::{Rc, Weak};
use std::time::Duration;

use ksni::menu::{CheckmarkItem, StandardItem};
use ksni::{Handle, MenuItem, TrayMethods};
use overlay_core::geom::{pt, Point};
use overlay_core::platform::{Action, MenuEntry, MenuKind, Platform, StatusAreaItem};

use crate::mainloop;
use crate::platform::LinuxPlatform;

/// The pixmap's side. The host scales it to its slot.
const ICON_PIXELS: u32 = 64;
/// The icon is redrawn this often (seconds): a few times a second is enough for a slowly turning record.
const ICON_PERIOD: f64 = 0.2;
const TITLE: &str = "Media Overlay";

/// What the tray host did, for the main loop.
#[derive(Debug, PartialEq)]
enum Event {
    Activate(i32, i32),
    SecondaryActivate,
    /// The menu row at this index was chosen.
    Menu(usize),
    MenuAboutToShow,
}

/// One row of the flat menu.
#[derive(Clone, Debug, PartialEq)]
enum Row {
    Separator,
    Label(String),
    Action { label: String, checked: bool },
}

/// The item as ksni serves it: whatever the main loop last pushed.
struct Sni {
    icon: Vec<ksni::Icon>,
    tooltip: (String, String),
    rows: Vec<Row>,
    events: async_channel::Sender<Event>,
}

impl Sni {
    fn send(&self, e: Event) {
        let _ = self.events.try_send(e);
    }
}

impl ksni::Tray for Sni {
    fn id(&self) -> String {
        "media-overlay".into()
    }

    fn title(&self) -> String {
        TITLE.into()
    }

    fn icon_pixmap(&self) -> Vec<ksni::Icon> {
        self.icon.clone()
    }

    fn tool_tip(&self) -> ksni::ToolTip {
        let title = if self.tooltip.0.is_empty() { TITLE.into() } else { self.tooltip.0.clone() };
        ksni::ToolTip { title, description: self.tooltip.1.clone(), ..Default::default() }
    }

    fn activate(&mut self, x: i32, y: i32) {
        self.send(Event::Activate(x, y));
    }

    fn secondary_activate(&mut self, _: i32, _: i32) {
        self.send(Event::SecondaryActivate);
    }

    fn menu_about_to_show(&mut self) {
        self.send(Event::MenuAboutToShow);
    }

    fn menu(&self) -> Vec<MenuItem<Self>> {
        let rows = self.rows.iter().enumerate();
        rows.map(|(i, row)| {
            let activate = Box::new(move |s: &mut Sni| s.send(Event::Menu(i)));
            match row {
                Row::Separator => MenuItem::Separator,
                Row::Label(label) => StandardItem { label: label.clone(), enabled: false, ..Default::default() }.into(),
                Row::Action { label, checked: true } => CheckmarkItem { label: label.clone(), checked: true, activate, ..Default::default() }.into(),
                Row::Action { label, .. } => StandardItem { label: label.clone(), activate, ..Default::default() }.into(),
            }
        })
        .collect()
    }
}

/// Premultiplied RGBA into the tray protocol's straight-alpha A, R, G, B bytes.
fn straight_argb(rgba: &[u8]) -> Vec<u8> {
    let pixel = |p: &[u8; 4]| {
        let a = u32::from(p[3]);
        let c = |v: u8| if a == 0 || a == 255 { v } else { (u32::from(v) * 255 / a).min(255) as u8 };
        [p[3], c(p[0]), c(p[1]), c(p[2])]
    };
    rgba.as_chunks::<4>().0.iter().flat_map(pixel).collect()
}

/// The core's menu entries as rows, with the action behind each row.
fn rows(entries: &[MenuEntry]) -> (Vec<Row>, Vec<Option<Action>>) {
    entries
        .iter()
        .map(|e| match &e.kind {
            MenuKind::Separator => (Row::Separator, None),
            MenuKind::Label => (Row::Label(e.title.clone()), None),
            MenuKind::Action(run) => (Row::Action { label: e.title.clone(), checked: e.checked }, Some(run.clone())),
        })
        .unzip()
}

fn spawn_local(f: impl Future<Output = ()> + 'static) {
    mainloop::init();
    glib::MainContext::ref_thread_default().spawn_local(f);
}

/// Serves `sni` on the session bus, handing its handle to `served` (None when there is no session bus).
fn serve(sni: Sni, served: impl FnOnce(Option<Handle<Sni>>) + 'static) {
    // A watcher (the tray host) may come later, or go and come back: ksni registers with it whenever it is there.
    spawn_local(async move {
        let handle = sni.assume_sni_available(true).spawn().await;
        if let Err(e) = &handle {
            eprintln!("media-overlay: could not put the record in the tray: {e}");
        }
        served(handle.ok());
    });
}

pub(crate) struct TrayItem {
    me: Weak<TrayItem>,
    platform: Weak<LinuxPlatform>,
    handle: RefCell<Option<Handle<Sni>>>,
    /// What ksni was last given, so only changes are pushed.
    shown: RefCell<Shown>,
    on_click: RefCell<Option<Rc<dyn Fn()>>>,
    on_context_menu: RefCell<Option<MenuProvider>>,
    /// The action behind each menu row.
    actions: RefCell<Vec<Option<Action>>>,
    highlighted: Cell<bool>,
    /// Where the icon was last clicked. Wayland can't tell us where the bar put it, so before the first
    /// click this is a guess: the top-right of the focused monitor, where Omarchy and Waybar keep the tray.
    clicked_at: Cell<Option<Point>>,
    last_icon: Cell<f64>,
    /// What the renderer draws the icon under.
    gpu_id: Cell<&'static str>,
}

type MenuProvider = Rc<dyn Fn() -> Vec<MenuEntry>>;
/// The icon's pixels, the tooltip and the menu rows.
type Shown = (Vec<u8>, (String, String), Vec<Row>);

/// What the controller holds; dropping it takes the icon out of the tray.
pub(crate) struct TrayHandle(pub Rc<TrayItem>);

impl TrayItem {
    pub fn new(platform: Weak<LinuxPlatform>) -> Option<Rc<TrayItem>> {
        let item = Rc::new_cyclic(|me| TrayItem {
            me: me.clone(),
            platform,
            handle: RefCell::new(None),
            shown: RefCell::default(),
            on_click: RefCell::new(None),
            on_context_menu: RefCell::new(None),
            actions: RefCell::new(Vec::new()),
            highlighted: Cell::new(false),
            clicked_at: Cell::new(None),
            last_icon: Cell::new(-1.0),
            gpu_id: Cell::new(""),
        });
        let (tx, rx) = async_channel::unbounded();
        let me = item.me.clone();
        mainloop::listen(rx, move |e| me.upgrade().map(|i| i.heard(e)).is_some());
        let me = item.me.clone();
        serve(Sni { icon: Vec::new(), tooltip: Default::default(), rows: Vec::new(), events: tx }, move |handle| {
            let Some(h) = handle else { return };
            // Out of the tray already: take the item off the bus again.
            let Some(i) = me.upgrade() else { return drop(h.shutdown()) };
            *i.handle.borrow_mut() = Some(h);
            i.last_icon.set(-1.0);
            i.refresh_menu();
        });
        let view: Rc<dyn crate::gpu::GpuView> = item.clone();
        item.gpu_id.set(crate::gpu::register(Rc::downgrade(&view)));
        Some(item)
    }

    fn heard(&self, e: Event) {
        match e {
            Event::Activate(x, y) => self.activated(x, y),
            Event::SecondaryActivate => self.click(),
            Event::MenuAboutToShow => self.refresh_menu(),
            // Later, not inside this dispatch: an action may take the record out of the tray and free it.
            Event::Menu(i) => {
                if let Some(run) = self.actions.borrow().get(i).cloned().flatten() {
                    mainloop::after(Duration::ZERO, move || run());
                }
            }
        }
    }

    /// Hands ksni what changed. Nothing is remembered before the item is on the bus, so it all goes once it is.
    fn push(&self, icon: Option<Vec<u8>>, tooltip: Option<(String, String)>, rows: Option<Vec<Row>>) {
        let Some(handle) = self.handle.borrow().clone() else { return };
        let mut shown = self.shown.borrow_mut();
        let icon = icon.filter(|v| *v != shown.0).inspect(|v| shown.0 = v.clone());
        let tooltip = tooltip.filter(|v| *v != shown.1).inspect(|v| shown.1 = v.clone());
        let rows = rows.filter(|v| *v != shown.2).inspect(|v| shown.2 = v.clone());
        if icon.is_none() && tooltip.is_none() && rows.is_none() {
            return;
        }
        spawn_local(async move {
            handle
                .update(move |s| {
                    if let Some(data) = icon {
                        s.icon = vec![ksni::Icon { width: ICON_PIXELS as i32, height: ICON_PIXELS as i32, data }];
                    }
                    if let Some(t) = tooltip {
                        s.tooltip = t;
                    }
                    if let Some(r) = rows {
                        s.rows = r;
                    }
                })
                .await;
        });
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

    fn refresh_menu(&self) {
        let provider = self.on_context_menu.borrow().clone();
        let (rows, actions) = rows(&provider.map(|f| f()).unwrap_or_default());
        *self.actions.borrow_mut() = actions;
        self.push(None, None, Some(rows));
    }

    /// Called every frame by the platform; redraws the icon (and refreshes the menu) a few times a second.
    pub fn frame(&self, now: f64) {
        let last = self.last_icon.get();
        if last >= 0.0 && now - last < ICON_PERIOD {
            return;
        }
        self.last_icon.set(now);
        let Some(platform) = self.platform.upgrade() else { return };
        let Some(content) = platform.tray_content() else { return };
        self.push(None, Some(content.tooltip()), None);
        // The menu too, so a host that shows it straight away shows it current. Later: not inside the frame.
        let me = self.me.clone();
        mainloop::after(Duration::ZERO, move || me.upgrade().into_iter().for_each(|i| i.refresh_menu()));

        // Drawn with the GPU's next batch, and handed to the tray once it is done.
        crate::gpu::request(self.gpu_id.get());
    }
}

impl Drop for TrayItem {
    fn drop(&mut self) {
        if let Some(h) = self.handle.take() {
            // Asked now; the bus name goes as soon as ksni's thread gets to it.
            drop(h.shutdown());
        }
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
        if img.width == ICON_PIXELS && img.height == ICON_PIXELS {
            self.push(Some(straight_argb(&img.pixels)), None, None);
        }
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

/// A StatusNotifierWatcher on the session bus means a tray will show our icon (Waybar, the Omarchy shell, KDE...).
pub fn host_present() -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else { return false };
    let (dbus, watcher) = ("org.freedesktop.DBus", "org.kde.StatusNotifierWatcher");
    let reply = bus.call_sync(
        Some(dbus),
        "/org/freedesktop/DBus",
        dbus,
        "NameHasOwner",
        Some(&glib::prelude::ToVariant::to_variant(&(watcher,))),
        Some(glib::VariantTy::new("(b)").unwrap()),
        gio::DBusCallFlags::NONE,
        500,
        gio::Cancellable::NONE,
    );
    reply.ok().and_then(|v| v.get::<(bool,)>()).is_some_and(|t| t.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use std::io::{BufRead, BufReader};
    use std::process::{Command, Stdio};

    use glib::prelude::ToVariant;
    use glib::Variant;

    #[test]
    fn pixels_are_made_straight_and_reordered() {
        // A half-transparent red pixel and an opaque green one, premultiplied RGBA.
        assert_eq!(straight_argb(&[0x80, 0, 0, 0x80, 0, 255, 0, 255]), [0x80, 255, 0, 0, 255, 0, 255, 0]);
    }

    #[test]
    fn menu_entries_become_rows() {
        let entries = [MenuEntry::label("Song"), MenuEntry::separator(), MenuEntry::action("Vinyl", || {}).checked(true), MenuEntry::action("Quit", || {})];
        let (rows, actions) = rows(&entries);
        let action = |label: &str, checked| Row::Action { label: label.into(), checked };
        assert_eq!(rows, [Row::Label("Song".into()), Row::Separator, action("Vinyl", true), action("Quit", false)]);
        assert_eq!(actions.iter().map(Option::is_some).collect::<Vec<_>>(), [false, false, true, true]);
    }

    /// A private session bus, so the test never touches the real one. None when dbus-daemon isn't installed.
    fn private_bus() -> Option<(std::process::Child, String)> {
        let exe = crate::process::which("dbus-daemon")?;
        let conf = std::env::temp_dir().join(format!("media-overlay-test-bus-{}.conf", std::process::id()));
        std::fs::write(
            &conf,
            "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
             <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
        )
        .ok()?;
        let mut child =
            Command::new(exe).arg(format!("--config-file={}", conf.display())).args(["--nofork", "--print-address"]).stdout(Stdio::piped()).spawn().ok()?;
        let mut address = String::new();
        BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
        Some((child, address.trim().to_string()))
    }

    /// A call whose reply is waited for by spinning the main loop.
    fn call(conn: &gio::DBusConnection, dest: &str, path: &str, iface: &str, method: &str, args: Variant) -> Variant {
        let slot: Rc<RefCell<Option<Result<Variant, glib::Error>>>> = Rc::default();
        let out = slot.clone();
        conn.call(Some(dest), path, iface, method, Some(&args), None, gio::DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, move |r| {
            *out.borrow_mut() = Some(r)
        });
        assert!(mainloop::spin_until(Duration::from_secs(6), || slot.borrow().is_some()), "{method} got no reply");
        let reply = slot.borrow_mut().take().unwrap();
        reply.unwrap_or_else(|e| panic!("{method}: {e}"))
    }

    #[test]
    fn serves_an_item_and_a_menu_and_registers_with_a_watcher() {
        let Some((mut daemon, address)) = private_bus() else {
            eprintln!("skipped: no dbus-daemon on PATH");
            return;
        };
        // ksni connects to the session bus it finds here; no other test uses it.
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &address);
        mainloop::in_own_context(|| {
            let flags = gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION;
            let us = gio::DBusConnection::for_address_sync(&address, flags, None, gio::Cancellable::NONE).unwrap();

            // A stand-in watcher.
            let registered: Rc<RefCell<Vec<String>>> = Rc::default();
            let node = gio::DBusNodeInfo::for_xml(
                "<node><interface name='org.kde.StatusNotifierWatcher'><method name='RegisterStatusNotifierItem'>\
                 <arg type='s' name='service' direction='in'/></method></interface></node>",
            )
            .unwrap();
            let seen = registered.clone();
            let _reg = us
                .register_object("/StatusNotifierWatcher", &node.interfaces()[0])
                .method_call(move |_, _, _, _, _, params, inv| {
                    seen.borrow_mut().push(params.get::<(String,)>().unwrap().0);
                    inv.return_value(None);
                })
                .build()
                .unwrap();
            let dbus = "org.freedesktop.DBus";
            call(&us, dbus, "/org/freedesktop/DBus", dbus, "RequestName", ("org.kde.StatusNotifierWatcher", 0u32).to_variant());

            let (tx, rx) = async_channel::unbounded();
            let handle: Rc<RefCell<Option<Handle<Sni>>>> = Rc::default();
            let h = handle.clone();
            let rows = vec![Row::Label("Song".into()), Row::Separator, Row::Action { label: "Vinyl".into(), checked: true }, Row::Action { label: "Next".into(), checked: false }];
            let icon = vec![ksni::Icon { width: 1, height: 1, data: vec![255, 1, 2, 3] }];
            serve(Sni { icon, tooltip: ("Song".into(), "Band".into()), rows, events: tx }, move |r| *h.borrow_mut() = r);
            assert!(mainloop::spin_until(Duration::from_secs(6), || !registered.borrow().is_empty()), "the item never registered");
            let name = registered.borrow()[0].clone();

            let get = |iface: &str, prop: &str| {
                let path = if iface.ends_with("dbusmenu") { "/MenuBar" } else { "/StatusNotifierItem" };
                call(&us, &name, path, "org.freedesktop.DBus.Properties", "Get", (iface, prop).to_variant()).child_value(0).as_variant().unwrap()
            };
            let item = "org.kde.StatusNotifierItem";
            assert_eq!(get(item, "Title").get::<String>().unwrap(), TITLE);
            assert_eq!(get(item, "Id").get::<String>().unwrap(), "media-overlay");
            let (w, h, data) = get(item, "IconPixmap").child_value(0).get::<(i32, i32, Vec<u8>)>().unwrap();
            assert_eq!((w, h, data), (1, 1, vec![255, 1, 2, 3]));
            let tip = get(item, "ToolTip").get::<(String, Vec<(i32, i32, Vec<u8>)>, String, String)>().unwrap();
            assert_eq!((tip.2.as_str(), tip.3.as_str()), ("Song", "Band"));

            let menu = "com.canonical.dbusmenu";
            let layout = call(&us, &name, "/MenuBar", menu, "GetLayout", (0i32, -1i32, Vec::<String>::new()).to_variant());
            let (_, (_, _, kids)) = layout.get::<(u32, (i32, HashMap<String, Variant>, Vec<Variant>))>().unwrap();
            let props: Vec<(i32, HashMap<String, Variant>)> =
                kids.iter().map(|k| k.as_variant().unwrap_or(k.clone()).get::<(i32, HashMap<String, Variant>, Vec<Variant>)>().map(|t| (t.0, t.1)).unwrap()).collect();
            assert_eq!(props.len(), 4);
            assert_eq!(props[0].1["enabled"].get::<bool>(), Some(false));
            assert_eq!(props[1].1["type"].get::<String>().unwrap(), "separator");
            assert_eq!(props[2].1["label"].get::<String>().unwrap(), "Vinyl");
            assert_eq!(props[2].1["toggle-state"].get::<i32>(), Some(1));

            // Clicks and the menu come back as events, in order.
            call(&us, &name, "/MenuBar", menu, "Event", (props[3].0, "clicked", 0i32.to_variant(), 0u32).to_variant());
            call(&us, &name, "/StatusNotifierItem", item, "Activate", (10i32, 20i32).to_variant());
            call(&us, &name, "/StatusNotifierItem", item, "SecondaryActivate", (0i32, 0i32).to_variant());
            let events: Rc<RefCell<Vec<Event>>> = Rc::default();
            let log = events.clone();
            mainloop::listen(rx, move |e| {
                log.borrow_mut().push(e);
                true
            });
            assert!(mainloop::spin_until(Duration::from_secs(3), || events.borrow().len() >= 3));
            assert_eq!(*events.borrow(), [Event::Menu(3), Event::Activate(10, 20), Event::SecondaryActivate]);

            // What the main loop pushes is what the host reads next.
            let h = handle.borrow().clone().expect("served");
            let done = Rc::new(Cell::new(false));
            let d = done.clone();
            spawn_local(async move {
                h.update(|s| s.tooltip = ("Other".into(), String::new())).await;
                d.set(true);
            });
            assert!(mainloop::spin_until(Duration::from_secs(3), || done.get()));
            assert_eq!(get(item, "ToolTip").get::<(String, Vec<(i32, i32, Vec<u8>)>, String, String)>().unwrap().2, "Other");
        });
        let _ = daemon.kill();
        let _ = daemon.wait();
    }
}
