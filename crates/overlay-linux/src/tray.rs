//! A StatusNotifierItem (the freedesktop/KDE tray protocol) with a com.canonical.dbusmenu menu, served over
//! D-Bus with GIO. Waybar, the Omarchy shell (Quickshell), KDE and most GNOME tray extensions show these.
//!
//! The item owns a bus name, exports `/StatusNotifierItem` and `/MenuBar`, and registers itself with the
//! StatusNotifierWatcher whenever one is on the bus. Everything runs on the GLib main loop.

use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::{Rc, Weak};

use gio::prelude::*;
use gio::{BusNameWatcherFlags, BusType, DBusCallFlags, DBusConnection, DBusMethodInvocation, DBusNodeInfo};
use glib::prelude::ToVariant;
use glib::{Variant, VariantTy};

const ITEM_PATH: &str = "/StatusNotifierItem";
const MENU_PATH: &str = "/MenuBar";
const ITEM_IFACE: &str = "org.kde.StatusNotifierItem";
const MENU_IFACE: &str = "com.canonical.dbusmenu";
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
/// Separators get ids from here up, so they never clash with the rows the core numbers from 1.
const SEPARATOR_BASE: i32 = 100_000;

const SNI_XML: &str = "<node><interface name='org.kde.StatusNotifierItem'>\
<property name='Category' type='s' access='read'/>\
<property name='Id' type='s' access='read'/>\
<property name='Title' type='s' access='read'/>\
<property name='Status' type='s' access='read'/>\
<property name='WindowId' type='i' access='read'/>\
<property name='IconName' type='s' access='read'/>\
<property name='IconPixmap' type='a(iiay)' access='read'/>\
<property name='OverlayIconName' type='s' access='read'/>\
<property name='AttentionIconName' type='s' access='read'/>\
<property name='ToolTip' type='(sa(iiay)ss)' access='read'/>\
<property name='ItemIsMenu' type='b' access='read'/>\
<property name='Menu' type='o' access='read'/>\
<method name='ContextMenu'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>\
<method name='Activate'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>\
<method name='SecondaryActivate'><arg name='x' type='i' direction='in'/><arg name='y' type='i' direction='in'/></method>\
<method name='Scroll'><arg name='delta' type='i' direction='in'/><arg name='orientation' type='s' direction='in'/></method>\
<signal name='NewTitle'/><signal name='NewIcon'/><signal name='NewAttentionIcon'/>\
<signal name='NewOverlayIcon'/><signal name='NewToolTip'/>\
<signal name='NewStatus'><arg name='status' type='s'/></signal>\
</interface></node>";

const MENU_XML: &str = "<node><interface name='com.canonical.dbusmenu'>\
<property name='Version' type='u' access='read'/>\
<property name='TextDirection' type='s' access='read'/>\
<property name='Status' type='s' access='read'/>\
<property name='IconThemePath' type='as' access='read'/>\
<method name='GetLayout'><arg type='i' name='parentId' direction='in'/><arg type='i' name='recursionDepth' direction='in'/>\
<arg type='as' name='propertyNames' direction='in'/><arg type='u' name='revision' direction='out'/>\
<arg type='(ia{sv}av)' name='layout' direction='out'/></method>\
<method name='GetGroupProperties'><arg type='ai' name='ids' direction='in'/><arg type='as' name='propertyNames' direction='in'/>\
<arg type='a(ia{sv})' name='properties' direction='out'/></method>\
<method name='GetProperty'><arg type='i' name='id' direction='in'/><arg type='s' name='name' direction='in'/>\
<arg type='v' name='value' direction='out'/></method>\
<method name='Event'><arg type='i' name='id' direction='in'/><arg type='s' name='eventId' direction='in'/>\
<arg type='v' name='data' direction='in'/><arg type='u' name='timestamp' direction='in'/></method>\
<method name='EventGroup'><arg type='a(isvu)' name='events' direction='in'/><arg type='ai' name='idErrors' direction='out'/></method>\
<method name='AboutToShow'><arg type='i' name='id' direction='in'/><arg type='b' name='needUpdate' direction='out'/></method>\
<method name='AboutToShowGroup'><arg type='ai' name='ids' direction='in'/><arg type='ai' name='updatesNeeded' direction='out'/>\
<arg type='ai' name='idErrors' direction='out'/></method>\
<signal name='ItemsPropertiesUpdated'><arg type='a(ia{sv})' name='updatedProps'/><arg type='a(ia{s})' name='removedProps'/></signal>\
<signal name='LayoutUpdated'><arg type='u' name='revision'/><arg type='i' name='parent'/></signal>\
<signal name='ItemActivationRequested'><arg type='i' name='id'/><arg type='u' name='timestamp'/></signal>\
</interface></node>";

// MARK: menu rows

/// One row of the flat menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuRow {
    pub id: i32,
    pub label: String,
    pub enabled: bool,
    /// None: not a toggle. Some(checked).
    pub toggle: Option<bool>,
    pub separator: bool,
}

impl MenuRow {
    pub fn separator(index: usize) -> MenuRow {
        MenuRow { id: SEPARATOR_BASE + index as i32, label: String::new(), enabled: false, toggle: None, separator: true }
    }
}

/// A row's dbusmenu properties.
fn row_props_map(r: &MenuRow) -> HashMap<String, Variant> {
    let mut p: HashMap<String, Variant> = HashMap::new();
    if r.separator {
        p.insert("type".into(), "separator".to_variant());
    } else {
        p.insert("label".into(), r.label.to_variant());
        p.insert("enabled".into(), r.enabled.to_variant());
        if let Some(checked) = r.toggle {
            p.insert("toggle-type".into(), "checkmark".to_variant());
            p.insert("toggle-state".into(), i32::from(checked).to_variant());
        }
    }
    p.insert("visible".into(), true.to_variant());
    p
}

/// A row's dbusmenu properties as an `a{sv}`.
fn row_props(r: &MenuRow) -> Variant {
    row_props_map(r).to_variant()
}

/// `(ia{sv}av)`: a row with no children.
fn row_layout(r: &MenuRow) -> Variant {
    Variant::tuple_from_iter([r.id.to_variant(), row_props(r), Vec::<Variant>::new().to_variant()])
}

/// `(ia{sv}av)`: the root, with every row under it.
fn root_layout(rows: &[MenuRow]) -> Variant {
    let mut p: HashMap<String, Variant> = HashMap::new();
    p.insert("children-display".into(), "submenu".to_variant());
    let kids: Vec<Variant> = rows.iter().map(row_layout).collect();
    Variant::tuple_from_iter([0i32.to_variant(), p.to_variant(), kids.to_variant()])
}

/// `(ia{sv})` for each of `rows`.
fn group_properties(rows: &[&MenuRow]) -> Variant {
    let items = rows.iter().map(|r| Variant::tuple_from_iter([r.id.to_variant(), row_props(r)]));
    let array = Variant::array_from_iter_with_type(VariantTy::new("(ia{sv})").unwrap(), items);
    Variant::tuple_from_iter([array])
}

/// Cairo's premultiplied ARGB32 words into the tray protocol's straight-alpha A, R, G, B bytes.
pub fn argb_to_straight(argb: &[u8], width: usize, height: usize, stride: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let v = u32::from_ne_bytes(argb[y * stride + x * 4..][..4].try_into().unwrap());
            let (a, mut r, mut g, mut b) = (v >> 24, (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF);
            if a > 0 && a < 255 {
                r = (r * 255 / a).min(255);
                g = (g * 255 / a).min(255);
                b = (b * 255 / a).min(255);
            }
            out.extend_from_slice(&[a as u8, r as u8, g as u8, b as u8]);
        }
    }
    out
}

// MARK: the item

/// What the host asks of the item. Each runs on the main loop, with no borrows held.
pub struct Callbacks {
    /// Left click. x and y are what the host passed, often 0.
    pub activate: Box<dyn Fn(i32, i32)>,
    /// Middle click.
    pub secondary_activate: Box<dyn Fn(i32, i32)>,
    /// delta, horizontal
    pub scroll: Box<dyn Fn(i32, bool)>,
    /// The host is about to show the menu: refresh it with `set_menu` now.
    pub menu_about_to_show: Box<dyn Fn()>,
    /// A menu row was chosen.
    pub menu_clicked: Box<dyn Fn(i32)>,
    /// The tray host (the watcher) accepted the item (true) or went away (false).
    pub host_changed: Box<dyn Fn(bool)>,
}

impl Default for Callbacks {
    fn default() -> Self {
        Callbacks {
            activate: Box::new(|_, _| {}),
            secondary_activate: Box::new(|_, _| {}),
            scroll: Box::new(|_, _| {}),
            menu_about_to_show: Box::new(|| {}),
            menu_clicked: Box::new(|_| {}),
            host_changed: Box::new(|_| {}),
        }
    }
}

struct Pixmap {
    width: i32,
    height: i32,
    /// A, R, G, B, straight alpha.
    argb: Vec<u8>,
}

struct State {
    id: String,
    title: String,
    status: String,
    tip_title: String,
    tip_body: String,
    icon: Option<Pixmap>,
    rows: Vec<MenuRow>,
    revision: u32,
    registered: bool,
}

struct Inner {
    bus: DBusConnection,
    bus_name: String,
    state: RefCell<State>,
    callbacks: RefCell<Rc<Callbacks>>,
    regs: RefCell<Vec<gio::RegistrationId>>,
    watcher: RefCell<Option<gio::WatcherId>>,
    /// Cancels a registration call still in flight when the item goes away.
    cancel: gio::Cancellable,
}

pub struct Tray {
    inner: Rc<Inner>,
}

thread_local! {
    static COUNTER: Cell<u32> = const { Cell::new(0) };
}

impl Tray {
    /// Exports the item on the session bus. None when there is no session bus.
    pub fn new(id: &str, title: &str, callbacks: Callbacks) -> Option<Tray> {
        let bus = match gio::bus_get_sync(BusType::Session, gio::Cancellable::NONE) {
            Ok(b) => b,
            Err(e) => {
                eprintln!("media-overlay: no session bus: {e}");
                return None;
            }
        };
        Tray::on(bus, id, title, callbacks)
    }

    pub fn on(bus: DBusConnection, id: &str, title: &str, callbacks: Callbacks) -> Option<Tray> {
        let n = COUNTER.with(|c| {
            c.set(c.get() + 1);
            c.get()
        });
        let inner = Rc::new(Inner {
            bus: bus.clone(),
            bus_name: format!("{ITEM_IFACE}-{}-{n}", std::process::id()),
            state: RefCell::new(State {
                id: id.into(),
                title: title.into(),
                status: "Active".into(),
                tip_title: String::new(),
                tip_body: String::new(),
                icon: None,
                rows: Vec::new(),
                revision: 1,
                registered: false,
            }),
            callbacks: RefCell::new(Rc::new(callbacks)),
            regs: RefCell::new(Vec::new()),
            watcher: RefCell::new(None),
            cancel: gio::Cancellable::new(),
        });
        let tray = Tray { inner };
        if let Err(e) = tray.export() {
            eprintln!("media-overlay: could not export the tray item: {e}");
            return None;
        }
        Some(tray)
    }

    fn export(&self) -> Result<(), glib::Error> {
        let inner = &self.inner;
        let sni = DBusNodeInfo::for_xml(SNI_XML)?;
        let menu = DBusNodeInfo::for_xml(MENU_XML)?;
        let sni_iface = sni.interfaces().iter().next().expect("one interface").clone();
        let menu_iface = menu.interfaces().iter().next().expect("one interface").clone();

        let weak = Rc::downgrade(inner);
        let w2 = weak.clone();
        let item = inner
            .bus
            .register_object(ITEM_PATH, &sni_iface)
            .method_call(move |_, _, _, _, method, params, inv| {
                if let Some(i) = weak.upgrade() {
                    item_method(&i, method, &params, inv);
                }
            })
            .property(move |_, _, _, _, prop| w2.upgrade().map(|i| item_property(&i, prop)).unwrap_or_else(|| "".to_variant()))
            .build()?;

        let weak = Rc::downgrade(inner);
        let w2 = weak.clone();
        let menu_reg = inner
            .bus
            .register_object(MENU_PATH, &menu_iface)
            .method_call(move |_, _, _, _, method, params, inv| {
                if let Some(i) = weak.upgrade() {
                    menu_method(&i, method, &params, inv);
                }
            })
            .property(move |_, _, _, _, prop| w2.upgrade().map(|i| menu_property(&i, prop)).unwrap_or_else(|| "".to_variant()))
            .build()?;
        inner.regs.borrow_mut().extend([item, menu_reg]);

        // Our own name, so hosts can find the item by it. (Asked for directly: gio-rs's own-name helper
        // panics inside a C callback when the bus goes away.)
        let weak = Rc::downgrade(inner);
        inner.bus.call(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "RequestName",
            Some(&(inner.bus_name.as_str(), 0u32).to_variant()),
            None,
            DBusCallFlags::NONE,
            -1,
            Some(&inner.cancel),
            move |result| {
                let Some(i) = weak.upgrade() else { return };
                match result {
                    Ok(_) => watch_for_host(&i),
                    Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => {}
                    Err(e) => eprintln!("media-overlay: could not take the tray bus name: {e}"),
                }
            },
        );
        Ok(())
    }

    /// Replaces the callbacks the host's requests go to.
    pub fn set_callbacks(&self, callbacks: Callbacks) {
        *self.inner.callbacks.borrow_mut() = Rc::new(callbacks);
    }

    /// The bus name the item registered under.
    pub fn bus_name(&self) -> &str {
        &self.inner.bus_name
    }

    /// True once a watcher has accepted the item.
    pub fn is_registered(&self) -> bool {
        self.inner.state.borrow().registered
    }

    /// The icon, as Cairo ARGB32 pixels (premultiplied, host byte order). Announced only when it changed.
    pub fn set_icon(&self, width: i32, height: i32, stride: i32, argb: &[u8]) {
        if width <= 0 || height <= 0 || argb.len() < (stride * height) as usize {
            return;
        }
        let straight = argb_to_straight(argb, width as usize, height as usize, stride as usize);
        {
            let mut s = self.inner.state.borrow_mut();
            if s.icon.as_ref().is_some_and(|p| p.width == width && p.height == height && p.argb == straight) {
                return;
            }
            s.icon = Some(Pixmap { width, height, argb: straight });
        }
        self.inner.emit(ITEM_PATH, ITEM_IFACE, "NewIcon", None);
    }

    pub fn set_tooltip(&self, title: &str, body: &str) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.tip_title == title && s.tip_body == body {
                return;
            }
            s.tip_title = title.into();
            s.tip_body = body.into();
        }
        self.inner.emit(ITEM_PATH, ITEM_IFACE, "NewToolTip", None);
    }

    /// "Active" or "Passive" (hosts may hide passive items).
    pub fn set_status(&self, status: &str) {
        {
            let mut s = self.inner.state.borrow_mut();
            if s.status == status {
                return;
            }
            s.status = status.into();
        }
        self.inner.emit(ITEM_PATH, ITEM_IFACE, "NewStatus", Some(&(status,).to_variant()));
    }

    /// Replaces the whole (flat) menu, telling the host only when something changed.
    pub fn set_menu(&self, rows: Vec<MenuRow>) {
        let revision = {
            let mut s = self.inner.state.borrow_mut();
            if s.rows == rows {
                return;
            }
            s.rows = rows;
            s.revision += 1;
            s.revision
        };
        self.inner.emit(MENU_PATH, MENU_IFACE, "LayoutUpdated", Some(&(revision, 0i32).to_variant()));
    }
}

impl Drop for Tray {
    fn drop(&mut self) {
        let inner = &self.inner;
        inner.cancel.cancel();
        if let Some(w) = inner.watcher.borrow_mut().take() {
            gio::bus_unwatch_name(w);
        }
        // Let go of the name now, not whenever the connection closes.
        inner.bus.call(
            Some("org.freedesktop.DBus"),
            "/org/freedesktop/DBus",
            "org.freedesktop.DBus",
            "ReleaseName",
            Some(&(inner.bus_name.as_str(),).to_variant()),
            None,
            DBusCallFlags::NONE,
            -1,
            gio::Cancellable::NONE,
            |_| {},
        );
        for r in inner.regs.borrow_mut().drain(..) {
            let _ = inner.bus.unregister_object(r);
        }
    }
}

impl Inner {
    fn emit(&self, path: &str, iface: &str, signal: &str, args: Option<&Variant>) {
        let _ = self.bus.emit_signal(None, path, iface, signal, args);
    }

    /// The callbacks, cloned out so none of our borrows are held while they run.
    fn callbacks(&self) -> Rc<Callbacks> {
        self.callbacks.borrow().clone()
    }
}

// MARK: registering with the watcher

fn watch_for_host(inner: &Rc<Inner>) {
    if inner.watcher.borrow().is_some() {
        return;
    }
    let (appeared, vanished) = (Rc::downgrade(inner), Rc::downgrade(inner));
    let id = gio::bus_watch_name_on_connection(
        &inner.bus,
        WATCHER,
        BusNameWatcherFlags::NONE,
        move |conn, _, _| {
            if let Some(i) = appeared.upgrade() {
                register(&i, &conn);
            }
        },
        move |_, _| {
            if let Some(i) = vanished.upgrade() {
                let was = std::mem::replace(&mut i.state.borrow_mut().registered, false);
                if was {
                    (i.callbacks().host_changed)(false);
                }
            }
        },
    );
    *inner.watcher.borrow_mut() = Some(id);
}

fn register(inner: &Rc<Inner>, conn: &DBusConnection) {
    let weak: Weak<Inner> = Rc::downgrade(inner);
    conn.call(
        Some(WATCHER),
        "/StatusNotifierWatcher",
        WATCHER,
        "RegisterStatusNotifierItem",
        Some(&(inner.bus_name.as_str(),).to_variant()),
        None,
        DBusCallFlags::NONE,
        -1,
        Some(&inner.cancel),
        move |result| {
            // Cancelled: the item is gone.
            let Some(i) = weak.upgrade() else { return };
            match result {
                Ok(_) => {
                    i.state.borrow_mut().registered = true;
                    (i.callbacks().host_changed)(true);
                }
                Err(e) if e.matches(gio::IOErrorEnum::Cancelled) => {}
                Err(e) => eprintln!("media-overlay: tray registration failed: {e}"),
            }
        },
    );
}

// MARK: org.kde.StatusNotifierItem

fn item_method(inner: &Rc<Inner>, method: &str, params: &Variant, inv: DBusMethodInvocation) {
    // Reply first: a callback may take the whole record out of the tray.
    inv.return_value(None);
    let cb = inner.callbacks();
    match method {
        "Activate" | "SecondaryActivate" => {
            let (x, y) = params.get::<(i32, i32)>().unwrap_or((0, 0));
            if method == "Activate" {
                (cb.activate)(x, y)
            } else {
                (cb.secondary_activate)(x, y)
            }
        }
        "Scroll" => {
            let (delta, orientation) = params.get::<(i32, String)>().unwrap_or((0, String::new()));
            (cb.scroll)(delta, orientation.eq_ignore_ascii_case("horizontal"));
        }
        // ContextMenu: the host shows the dbusmenu itself.
        _ => {}
    }
}

fn pixmaps(icon: &Option<Pixmap>) -> Variant {
    let list: Vec<(i32, i32, Vec<u8>)> = icon.iter().map(|p| (p.width, p.height, p.argb.clone())).collect();
    list.to_variant()
}

fn item_property(inner: &Rc<Inner>, prop: &str) -> Variant {
    let s = inner.state.borrow();
    match prop {
        "Category" => "ApplicationStatus".to_variant(),
        "Id" => s.id.to_variant(),
        "Title" => s.title.to_variant(),
        "Status" => s.status.to_variant(),
        "WindowId" => 0i32.to_variant(),
        "IconName" | "OverlayIconName" | "AttentionIconName" => "".to_variant(),
        "IconPixmap" => pixmaps(&s.icon),
        "ToolTip" => {
            let title = if s.tip_title.is_empty() { &s.title } else { &s.tip_title };
            Variant::tuple_from_iter([String::new().to_variant(), pixmaps(&None), title.to_variant(), s.tip_body.to_variant()])
        }
        "ItemIsMenu" => false.to_variant(),
        "Menu" => glib::variant::ObjectPath::try_from(MENU_PATH).expect("a valid path").to_variant(),
        _ => "".to_variant(),
    }
}

// MARK: com.canonical.dbusmenu

fn menu_property(_: &Rc<Inner>, prop: &str) -> Variant {
    match prop {
        "Version" => 3u32.to_variant(),
        "TextDirection" => "ltr".to_variant(),
        "Status" => "normal".to_variant(),
        "IconThemePath" => Vec::<String>::new().to_variant(),
        _ => "".to_variant(),
    }
}

fn menu_click(inner: &Rc<Inner>, id: i32, event: &str) {
    if event == "clicked" && id > 0 && id < SEPARATOR_BASE {
        (inner.callbacks().menu_clicked)(id);
    }
}

fn menu_method(inner: &Rc<Inner>, method: &str, params: &Variant, inv: DBusMethodInvocation) {
    match method {
        "GetLayout" => {
            let (parent, _depth, _props) = params.get::<(i32, i32, Vec<String>)>().unwrap_or((0, -1, Vec::new()));
            if parent == 0 {
                (inner.callbacks().menu_about_to_show)();
            }
            let s = inner.state.borrow();
            let layout = if parent == 0 {
                root_layout(&s.rows)
            } else if let Some(r) = s.rows.iter().find(|r| r.id == parent) {
                row_layout(r)
            } else {
                drop(s);
                inv.return_dbus_error("com.canonical.dbusmenu.Error", "no such item");
                return;
            };
            let reply = Variant::tuple_from_iter([s.revision.to_variant(), layout]);
            drop(s);
            inv.return_value(Some(&reply));
        }
        "GetGroupProperties" => {
            let (ids, _names) = params.get::<(Vec<i32>, Vec<String>)>().unwrap_or_default();
            let s = inner.state.borrow();
            // An empty id list means every item.
            let rows: Vec<&MenuRow> =
                if ids.is_empty() { s.rows.iter().collect() } else { ids.iter().filter_map(|id| s.rows.iter().find(|r| r.id == *id)).collect() };
            let reply = group_properties(&rows);
            drop(s);
            inv.return_value(Some(&reply));
        }
        "GetProperty" => {
            let (id, name) = params.get::<(i32, String)>().unwrap_or_default();
            let value = {
                let s = inner.state.borrow();
                s.rows.iter().find(|r| r.id == id).and_then(|r| row_props_map(r).remove(&name))
            };
            match value {
                // The reply is a `v`, so the value goes in a box of its own.
                Some(v) => inv.return_value(Some(&Variant::tuple_from_iter([v.to_variant()]))),
                None => inv.return_dbus_error("com.canonical.dbusmenu.Error", "no such property"),
            }
        }
        "Event" => {
            let (id, event, _data, _ts) = params.get::<(i32, String, Variant, u32)>().unwrap_or((0, String::new(), 0u8.to_variant(), 0));
            // Reply first: the handler may rebuild the menu.
            inv.return_value(None);
            menu_click(inner, id, &event);
        }
        "EventGroup" => {
            let events = params.get::<(Vec<(i32, String, Variant, u32)>,)>().map(|t| t.0).unwrap_or_default();
            inv.return_value(Some(&Variant::tuple_from_iter([Vec::<i32>::new().to_variant()])));
            for (id, event, _, _) in events {
                menu_click(inner, id, &event);
            }
        }
        "AboutToShow" => {
            let before = inner.state.borrow().revision;
            (inner.callbacks().menu_about_to_show)();
            let changed = inner.state.borrow().revision != before;
            inv.return_value(Some(&(changed,).to_variant()));
        }
        "AboutToShowGroup" => {
            (inner.callbacks().menu_about_to_show)();
            let none = Vec::<i32>::new().to_variant();
            inv.return_value(Some(&Variant::tuple_from_iter([none.clone(), none])));
        }
        _ => inv.return_dbus_error("org.freedesktop.DBus.Error.UnknownMethod", method),
    }
}

// MARK: finding a host

/// A StatusNotifierWatcher on the session bus means a tray will show our icon (Waybar, the Omarchy shell, KDE...).
pub fn host_present() -> bool {
    let Ok(bus) = gio::bus_get_sync(BusType::Session, gio::Cancellable::NONE) else { return false };
    let reply = bus.call_sync(
        Some("org.freedesktop.DBus"),
        "/org/freedesktop/DBus",
        "org.freedesktop.DBus",
        "NameHasOwner",
        Some(&(WATCHER,).to_variant()),
        Some(VariantTy::new("(b)").unwrap()),
        DBusCallFlags::NONE,
        500,
        gio::Cancellable::NONE,
    );
    reply.ok().and_then(|v| v.get::<(bool,)>()).map(|t| t.0).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mainloop;
    use std::io::{BufRead, BufReader};
    use std::process::{Child, Command, Stdio};
    use std::time::Duration;

    fn row(id: i32, label: &str, enabled: bool, toggle: Option<bool>) -> MenuRow {
        MenuRow { id, label: label.into(), enabled, toggle, separator: false }
    }

    #[test]
    fn rows_become_dbusmenu_properties() {
        assert_eq!(row_props(&row(3, "Vinyl", true, Some(true))).type_().to_string(), "a{sv}");
        let p = row_props_map(&row(3, "Vinyl", true, Some(true)));
        assert_eq!(p.get("label").cloned().unwrap().get::<String>().unwrap(), "Vinyl");
        assert_eq!(p.get("toggle-type").cloned().unwrap().get::<String>().unwrap(), "checkmark");
        assert_eq!(p.get("toggle-state").cloned().unwrap().get::<i32>().unwrap(), 1);
        assert!(p.get("enabled").cloned().unwrap().get::<bool>().unwrap());

        let plain = row_props_map(&row(4, "Quit", false, None));
        assert!(plain.get("toggle-type").cloned().is_none());
        let sep = row_props_map(&MenuRow::separator(2));
        assert_eq!(sep.get("type").cloned().unwrap().get::<String>().unwrap(), "separator");
        assert!(sep.get("label").cloned().is_none());
    }

    #[test]
    fn the_root_layout_has_the_dbusmenu_shape() {
        let l = root_layout(&[row(1, "A", true, None), MenuRow::separator(1)]);
        assert_eq!(l.type_().to_string(), "(ia{sv}av)");
        let (id, props, kids) = l.get::<(i32, HashMap<String, Variant>, Vec<Variant>)>().unwrap();
        assert_eq!(id, 0);
        assert_eq!(props["children-display"].get::<String>().unwrap(), "submenu");
        assert_eq!(kids.len(), 2);
        assert_eq!(kids[0].type_().to_string(), "(ia{sv}av)");
        assert_eq!(kids[0].get::<(i32, HashMap<String, Variant>, Vec<Variant>)>().unwrap().0, 1);
        assert_eq!(kids[1].get::<(i32, HashMap<String, Variant>, Vec<Variant>)>().unwrap().0, SEPARATOR_BASE + 1);
        assert_eq!(group_properties(&[]).type_().to_string(), "(a(ia{sv}))");
    }

    #[test]
    fn pixels_are_made_straight_and_reordered() {
        // One half-transparent red pixel and one opaque green one, as Cairo stores them.
        let words: [u32; 2] = [0x8080_0000, 0xFF00_FF00];
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes()).collect();
        let out = argb_to_straight(&bytes, 2, 1, 8);
        assert_eq!(&out[..4], &[0x80, 255, 0, 0]);
        assert_eq!(&out[4..], &[255, 0, 255, 0]);
        // Stride padding is skipped.
        let padded: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes().into_iter().chain([9u8; 4])).collect();
        assert_eq!(argb_to_straight(&padded, 1, 2, 8)[4..], [255, 0, 255, 0]);
    }

    struct Daemon(Child);
    impl Drop for Daemon {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// A private session bus, so the test never touches the real one. None when dbus-daemon isn't installed.
    fn private_bus() -> Option<(Daemon, String)> {
        let exe = crate::process::which("dbus-daemon")?;
        // Our own tiny config: the system's session.conf may listen on launchd, or include files that aren't there.
        let conf = std::env::temp_dir().join(format!("media-overlay-test-bus-{}.conf", std::process::id()));
        std::fs::write(
            &conf,
            "<busconfig><type>session</type><listen>unix:tmpdir=/tmp</listen><auth>EXTERNAL</auth>\
             <policy context=\"default\"><allow send_destination=\"*\" eavesdrop=\"true\"/>\
             <allow eavesdrop=\"true\"/><allow own=\"*\"/></policy></busconfig>",
        )
        .ok()?;
        let mut child = Command::new(exe)
            .arg(format!("--config-file={}", conf.display()))
            .args(["--nofork", "--print-address"])
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let mut address = String::new();
        BufReader::new(child.stdout.take()?).read_line(&mut address).ok()?;
        Some((Daemon(child), address.trim().to_string()))
    }

    fn client(address: &str) -> DBusConnection {
        gio::DBusConnection::for_address_sync(
            address,
            gio::DBusConnectionFlags::AUTHENTICATION_CLIENT | gio::DBusConnectionFlags::MESSAGE_BUS_CONNECTION,
            None,
            gio::Cancellable::NONE,
        )
        .expect("connect to the private bus")
    }

    /// A call whose reply is waited for by spinning the main loop (the server is on this thread).
    fn call(conn: &DBusConnection, dest: &str, path: &str, iface: &str, method: &str, args: Option<Variant>) -> Result<Variant, glib::Error> {
        let slot: Rc<RefCell<Option<Result<Variant, glib::Error>>>> = Rc::new(RefCell::new(None));
        let out = slot.clone();
        conn.call(Some(dest), path, iface, method, args.as_ref(), None, DBusCallFlags::NONE, 5000, gio::Cancellable::NONE, move |r| {
            *out.borrow_mut() = Some(r)
        });
        assert!(mainloop::spin_until(Duration::from_secs(6), || slot.borrow().is_some()), "{method} got no reply");
        let result = slot.borrow_mut().take().unwrap();
        result
    }

    fn get(conn: &DBusConnection, dest: &str, iface: &str, prop: &str) -> Variant {
        let path = if iface == ITEM_IFACE { ITEM_PATH } else { MENU_PATH };
        let r = call(conn, dest, path, "org.freedesktop.DBus.Properties", "Get", Some((iface, prop).to_variant())).unwrap();
        r.child_value(0).as_variant().unwrap()
    }

    #[test]
    fn serves_an_item_and_a_menu_and_registers_with_a_watcher() {
        let Some((_daemon, address)) = private_bus() else {
            eprintln!("skipped: no dbus-daemon on PATH");
            return;
        };
        mainloop::in_own_context(|| {
            // Nothing owns the watcher yet.
            let us = client(&address);
            let hostless = {
                let reply = call(&us, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some((WATCHER,).to_variant())).unwrap();
                reply.get::<(bool,)>().unwrap().0
            };
            assert!(!hostless);

            // A stand-in watcher on another connection.
            let watcher_bus = client(&address);
            let registered: Rc<RefCell<Vec<String>>> = Rc::default();
            let node = DBusNodeInfo::for_xml(
                "<node><interface name='org.kde.StatusNotifierWatcher'><method name='RegisterStatusNotifierItem'>\
                 <arg type='s' name='service' direction='in'/></method></interface></node>",
            )
            .unwrap();
            let iface = node.interfaces().iter().next().unwrap().clone();
            let seen = registered.clone();
            let _reg = watcher_bus
                .register_object("/StatusNotifierWatcher", &iface)
                .method_call(move |_, _, _, _, _, params, inv| {
                    seen.borrow_mut().push(params.get::<(String,)>().unwrap().0);
                    inv.return_value(None);
                })
                .build()
                .unwrap();
            call(&watcher_bus, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "RequestName", Some((WATCHER, 0u32).to_variant())).unwrap();

            // The item, on its own connection, with its callbacks writing to a log.
            let item_bus = client(&address);
            let log: Rc<RefCell<Vec<String>>> = Rc::default();
            let (l1, l2, l3, l4, l5) = (log.clone(), log.clone(), log.clone(), log.clone(), log.clone());
            let tray = Tray::on(
                item_bus,
                "media-overlay",
                "Media Overlay",
                Callbacks {
                    activate: Box::new(move |x, y| l1.borrow_mut().push(format!("activate {x},{y}"))),
                    secondary_activate: Box::new(move |_, _| l2.borrow_mut().push("secondary".into())),
                    scroll: Box::new(move |d, h| l3.borrow_mut().push(format!("scroll {d} {h}"))),
                    menu_about_to_show: Box::new(move || l4.borrow_mut().push("about".into())),
                    menu_clicked: Box::new(move |id| l5.borrow_mut().push(format!("clicked {id}"))),
                    host_changed: Box::new(|_| {}),
                },
            )
            .expect("export");
            let name = tray.bus_name().to_string();
            assert!(mainloop::spin_until(Duration::from_secs(6), || tray.is_registered()), "the item never registered");
            assert_eq!(*registered.borrow(), vec![name.clone()]);

            // Properties.
            assert_eq!(get(&us, &name, ITEM_IFACE, "Title").get::<String>().unwrap(), "Media Overlay");
            assert_eq!(get(&us, &name, ITEM_IFACE, "Id").get::<String>().unwrap(), "media-overlay");
            assert_eq!(get(&us, &name, ITEM_IFACE, "Status").get::<String>().unwrap(), "Active");
            assert_eq!(get(&us, &name, ITEM_IFACE, "Menu").str().unwrap(), MENU_PATH);
            assert_eq!(get(&us, &name, ITEM_IFACE, "IconPixmap").n_children(), 0);
            assert_eq!(get(&us, &name, MENU_IFACE, "Version").get::<u32>().unwrap(), 3);

            // The icon: a 2x1 pixmap, half-transparent red then opaque green.
            let words: [u32; 2] = [0x8080_0000, 0xFF00_FF00];
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_ne_bytes()).collect();
            tray.set_icon(2, 1, 8, &bytes);
            let px = get(&us, &name, ITEM_IFACE, "IconPixmap");
            let (w, h, data) = px.child_value(0).get::<(i32, i32, Vec<u8>)>().unwrap();
            assert_eq!((w, h), (2, 1));
            assert_eq!(data, vec![0x80, 255, 0, 0, 255, 0, 255, 0]);

            tray.set_tooltip("Song", "Band");
            let tip = get(&us, &name, ITEM_IFACE, "ToolTip").get::<(String, Vec<(i32, i32, Vec<u8>)>, String, String)>().unwrap();
            assert_eq!((tip.2.as_str(), tip.3.as_str()), ("Song", "Band"));

            // The menu.
            tray.set_menu(vec![row(1, "Play", true, None), MenuRow::separator(1), row(2, "Vinyl", true, Some(false)), row(3, "Now playing", false, None)]);
            let layout = call(&us, &name, MENU_PATH, MENU_IFACE, "GetLayout", Some((0i32, -1i32, Vec::<String>::new()).to_variant())).unwrap();
            assert!(log.borrow().contains(&"about".to_string()), "GetLayout should ask the app to refresh first");
            let (revision, root) = layout.get::<(u32, (i32, HashMap<String, Variant>, Vec<Variant>))>().unwrap();
            assert!(revision >= 2);
            assert_eq!(root.2.len(), 4);
            let (id, props, _) = root.2[2].get::<(i32, HashMap<String, Variant>, Vec<Variant>)>().unwrap();
            assert_eq!(id, 2);
            assert_eq!(props["label"].get::<String>().unwrap(), "Vinyl");
            assert_eq!(props["toggle-state"].get::<i32>().unwrap(), 0);

            let group = call(&us, &name, MENU_PATH, MENU_IFACE, "GetGroupProperties", Some((vec![1i32, 3], Vec::<String>::new()).to_variant())).unwrap();
            assert_eq!(group.child_value(0).n_children(), 2);
            let all = call(&us, &name, MENU_PATH, MENU_IFACE, "GetGroupProperties", Some((Vec::<i32>::new(), Vec::<String>::new()).to_variant())).unwrap();
            assert_eq!(all.child_value(0).n_children(), 4);
            let one = call(&us, &name, MENU_PATH, MENU_IFACE, "GetProperty", Some((3i32, "enabled").to_variant())).unwrap();
            assert!(!one.child_value(0).as_variant().unwrap().get::<bool>().unwrap());
            assert!(call(&us, &name, MENU_PATH, MENU_IFACE, "GetProperty", Some((99i32, "label").to_variant())).is_err());

            // Clicks.
            let click = |id: i32, event: &str| {
                call(&us, &name, MENU_PATH, MENU_IFACE, "Event", Some((id, event, 0u8.to_variant(), 0u32).to_variant())).unwrap();
            };
            click(2, "clicked");
            click(2, "hovered");
            click(SEPARATOR_BASE + 1, "clicked");
            assert!(mainloop::spin_until(Duration::from_secs(3), || log.borrow().contains(&"clicked 2".to_string())));
            assert_eq!(log.borrow().iter().filter(|l| l.starts_with("clicked")).count(), 1);

            call(&us, &name, ITEM_PATH, ITEM_IFACE, "Activate", Some((10i32, 20i32).to_variant())).unwrap();
            call(&us, &name, ITEM_PATH, ITEM_IFACE, "Scroll", Some((-1i32, "horizontal").to_variant())).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(3), || log.borrow().iter().any(|l| l == "scroll -1 true")));
            assert!(log.borrow().contains(&"activate 10,20".to_string()));

            // The host going away is noticed.
            watcher_bus.close_sync(gio::Cancellable::NONE).unwrap();
            assert!(mainloop::spin_until(Duration::from_secs(6), || !tray.is_registered()), "losing the watcher should clear the registration");

            assert!(!host_present_on(&us));
        });
    }

    fn host_present_on(conn: &DBusConnection) -> bool {
        let reply = call(conn, "org.freedesktop.DBus", "/org/freedesktop/DBus", "org.freedesktop.DBus", "NameHasOwner", Some((WATCHER,).to_variant())).unwrap();
        reply.get::<(bool,)>().unwrap().0
    }
}
