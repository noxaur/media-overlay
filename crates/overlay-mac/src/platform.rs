//! `Platform` for macOS: screens, preferences, the frame clock, click monitoring, and the factories for
//! everything else in this crate.

use std::cell::RefCell;
use std::rc::Rc;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::sel;
use objc2_app_kit::{NSApplication, NSEvent, NSEventMask, NSScreen, NSStatusBar};
use objc2_foundation::{NSNumber, NSRunLoop, NSRunLoopCommonModes, NSString, NSUserDefaults};
use objc2_quartz_core::CADisplayLink;
use overlay_core::audio::{AudioSource, OutputVolume};
use overlay_core::geom::Point;
use overlay_core::media::MediaController;
use overlay_core::platform::{Display, PlatformCapabilities, PreferenceStore, StatusAreaItem, StatusPanel, Token};
use overlay_core::Platform;

use crate::audio::ProcessTapAudio;
use crate::canvas_view::{ContentRef, RedrawHandle};
use crate::media::MediaRemoteMedia;
use crate::settings::MacSettingsWindow;
use crate::status_item::MacStatusItem;
use crate::status_panel::{MacStatusPanel, SharedPanel};
use crate::util::{mtm, on_main_after, point, rect, Target};
use crate::volume::SystemVolume;

/// Runs right after each controller frame; the app draws the scene, the icon and the card there.
pub type AfterFrame = Box<dyn Fn()>;

pub struct MacPlatform {
    prefs: Rc<UserDefaultsPreferences>,
    status_icon: RefCell<Option<ContentRef>>,
    status_panel_content: RefCell<Option<ContentRef>>,
    settings_content: RefCell<Option<ContentRef>>,
    prefers_glass: RefCell<Box<dyn Fn() -> bool>>,
    after_frame: Rc<RefCell<Option<AfterFrame>>>,

    status: RefCell<Option<RedrawHandle>>,
    panel: RefCell<Option<RedrawHandle>>,
    settings: RefCell<Option<MacSettingsWindow>>,
    clock: RefCell<Option<FrameClock>>,
}

impl Default for MacPlatform {
    fn default() -> Self {
        Self::new()
    }
}

impl MacPlatform {
    pub fn new() -> MacPlatform {
        MacPlatform {
            prefs: Rc::new(UserDefaultsPreferences),
            status_icon: RefCell::new(None),
            status_panel_content: RefCell::new(None),
            settings_content: RefCell::new(None),
            prefers_glass: RefCell::new(Box::new(|| true)),
            after_frame: Rc::new(RefCell::new(None)),
            status: RefCell::new(None),
            panel: RefCell::new(None),
            settings: RefCell::new(None),
            clock: RefCell::new(None),
        }
    }

    /// What the menu bar item shows (its width is the content's width). Without it there is no status item.
    pub fn set_status_icon(&self, content: ContentRef) {
        *self.status_icon.borrow_mut() = Some(content);
    }

    /// What fills the menu bar dropdown, and its size. Without it the record hangs under the bar on its own.
    pub fn set_status_panel(&self, content: ContentRef) {
        *self.status_panel_content.borrow_mut() = Some(content);
    }

    /// What fills the settings window. Without it there is no settings window.
    pub fn set_settings(&self, content: ContentRef) {
        *self.settings_content.borrow_mut() = Some(content);
    }

    /// Whether the dropdown is Liquid Glass (macOS 26+) or the older frosted popover.
    pub fn set_prefers_glass(&self, f: impl Fn() -> bool + 'static) {
        *self.prefers_glass.borrow_mut() = Box::new(f);
    }

    pub fn set_after_frame(&self, f: AfterFrame) {
        *self.after_frame.borrow_mut() = Some(f);
    }

    pub fn redraw_status_icon(&self) {
        redraw(&self.status);
    }

    pub fn redraw_status_panel(&self) {
        redraw(&self.panel);
    }

    pub(crate) fn follow_screen(&self, screen: Retained<NSScreen>) {
        let mut clock = self.clock.borrow_mut();
        let Some(clock) = clock.as_mut() else { return };
        if screen != clock.screen {
            clock.link.invalidate();
            clock.link = FrameClock::display_link(&screen, &clock.target);
            clock.screen = screen;
        }
    }

    pub fn set_menu_idle(&self, idle: bool) {
        if let Some(clock) = self.clock.borrow().as_ref() {
            crate::idle::set_idle(&clock.link, idle);
        }
    }

    pub fn redraw_settings(&self) {
        crate::idle::wake();
        if let Some(w) = self.settings.borrow().as_ref() {
            w.redraw();
        }
    }
}

/// Redraws what `handle` is for, and forgets the handle once that is gone.
fn redraw(handle: &RefCell<Option<RedrawHandle>>) {
    let alive = handle.borrow().as_ref().map(|h| h());
    if alive == Some(false) {
        *handle.borrow_mut() = None;
    }
}

fn display(screen: &NSScreen) -> Display {
    let (frame, visible) = (rect(screen.frame()), rect(screen.visibleFrame()));
    // An auto-hiding menu bar leaves the visible frame full height.
    let bottom = if visible.max_y() < frame.max_y() - 1.0 {
        visible.max_y()
    } else {
        frame.max_y() - NSStatusBar::systemStatusBar().thickness()
    };
    Display { frame, visible_frame: visible, menu_bar_bottom: Some(bottom) }
}

impl Platform for MacPlatform {
    fn supports_flag(&self, flag: overlay_core::FeatureFlag) -> bool {
        flag != overlay_core::FeatureFlag::LIQUID_GLASS || MacStatusPanel::supports_glass()
    }

    fn capabilities(&self) -> PlatformCapabilities {
        PlatformCapabilities::ALL
    }

    fn displays(&self) -> Vec<Display> {
        NSScreen::screens(mtm()).iter().map(|screen| display(&screen)).collect()
    }

    fn display_at(&self, p: Point) -> Option<Display> {
        // The tilt calculation runs every frame. Only query the selected screen's work area.
        let screens = NSScreen::screens(mtm());
        let selected = screens.iter().find(|s| rect(s.frame()).contains(p)).or_else(|| {
            screens.iter().min_by(|a, b| rect(a.frame()).distance_to(p).total_cmp(&rect(b.frame()).distance_to(p)))
        })?;
        Some(display(&selected))
    }

    /// NSScreen.main is the screen with the key window; for an accessory app that's the one with the menu bar in use.
    fn main_display(&self) -> Option<Display> {
        let mtm = mtm();
        let main = NSScreen::mainScreen(mtm).or_else(|| NSScreen::screens(mtm).iter().next())?;
        let frame = rect(main.frame());
        self.displays().into_iter().find(|d| d.frame == frame)
    }

    fn mouse_location(&self) -> Point {
        point(NSEvent::mouseLocation())
    }

    fn preferences(&self) -> Rc<dyn PreferenceStore> {
        self.prefs.clone()
    }

    fn make_media(&self) -> Rc<dyn MediaController> {
        Rc::new(MediaRemoteMedia::new())
    }

    fn make_audio(&self) -> Rc<dyn AudioSource> {
        Rc::new(ProcessTapAudio::new())
    }

    fn make_volume(&self) -> Option<Box<dyn OutputVolume>> {
        Some(Box::new(SystemVolume::new()))
    }

    fn make_status_item(&self) -> Option<Box<dyn StatusAreaItem>> {
        let content = self.status_icon.borrow().clone()?;
        let item = MacStatusItem::new(content);
        *self.status.borrow_mut() = Some(item.handle());
        Some(Box::new(item))
    }

    fn make_status_panel(&self) -> Option<Box<dyn StatusPanel>> {
        let content = self.status_panel_content.borrow().clone()?;
        let glass = (self.prefers_glass.borrow())();
        let panel = SharedPanel(Rc::new(MacStatusPanel::new(content, glass)));
        *self.panel.borrow_mut() = Some(panel.handle());
        Some(Box::new(panel))
    }

    fn has_settings(&self) -> bool {
        self.settings_content.borrow().is_some()
    }

    fn open_settings(&self) {
        if self.settings.borrow().is_none() {
            let Some(content) = self.settings_content.borrow().clone() else { return };
            *self.settings.borrow_mut() = Some(MacSettingsWindow::new(content));
        }
        if let Some(w) = self.settings.borrow().as_ref() {
            w.show();
        }
    }

    fn monitor_clicks_elsewhere(&self, handler: Box<dyn Fn()>) -> Option<Token> {
        let block = RcBlock::new(move |_e: std::ptr::NonNull<NSEvent>| handler());
        let token = NSEvent::addGlobalMonitorForEventsMatchingMask_handler(
            NSEventMask::LeftMouseDown | NSEventMask::RightMouseDown,
            &block,
        )?;
        Some(Box::new(ClickMonitor(token)))
    }

    fn start_frame_clock(&self, tick: Box<dyn FnMut(f64)>) {
        *self.clock.borrow_mut() = Some(FrameClock::new(tick, self.after_frame.clone()));
    }

    fn run_after(&self, delay: f64, f: Box<dyn FnOnce()>) {
        on_main_after(delay, f);
    }

    fn quit(&self) {
        NSApplication::sharedApplication(mtm()).terminate(None);
    }
}

/// Booleans in the app's own defaults domain, under the same keys the Swift version used.
struct UserDefaultsPreferences;

impl PreferenceStore for UserDefaultsPreferences {
    fn integer(&self, key: &str) -> Option<i32> {
        let v = NSUserDefaults::standardUserDefaults().objectForKey(&NSString::from_str(key))?;
        v.downcast_ref::<NSNumber>().map(|n| n.intValue())
    }

    fn set_integer(&self, key: &str, value: Option<i32>) {
        let d = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(key);
        match value {
            Some(n) => d.setInteger_forKey(n as isize, &key),
            None => d.removeObjectForKey(&key),
        }
    }

    fn value(&self, key: &str) -> Option<bool> {
        let d = NSUserDefaults::standardUserDefaults();
        let v = d.objectForKey(&NSString::from_str(key))?;
        v.downcast_ref::<NSNumber>().map(|n| n.boolValue())
    }

    fn set(&self, key: &str, value: Option<bool>) {
        let d = NSUserDefaults::standardUserDefaults();
        let key = NSString::from_str(key);
        match value {
            Some(b) => d.setBool_forKey(b, &key),
            None => d.removeObjectForKey(&key),
        }
    }
}

/// A global mouse-down monitor that lasts as long as this object.
struct ClickMonitor(Retained<AnyObject>);

impl Drop for ClickMonitor {
    fn drop(&mut self) {
        // SAFETY: the object came from addGlobalMonitorForEvents.
        unsafe { NSEvent::removeMonitor(&self.0) };
    }
}

/// A screen link can animate the status item even while the window is hidden.
/// Common modes keep it running during menu tracking.
struct FrameClock {
    link: Retained<CADisplayLink>,
    target: Retained<Target>,
    screen: Retained<NSScreen>,
}

impl FrameClock {
    fn new(tick: Box<dyn FnMut(f64)>, after: Rc<RefCell<Option<AfterFrame>>>) -> FrameClock {
        let mtm = mtm();
        let tick = RefCell::new(tick);
        let cadence = crate::cadence::Cadence::default();
        let target = Target::new(mtm, move |link| {
            // A frame can fire inside a nested run loop (menu tracking) while another is mid-way; skip that one.
            if let (Ok(mut tick), Some(link)) = (tick.try_borrow_mut(), link.and_then(|l| l.downcast_ref::<CADisplayLink>())) {
                if !cadence.due(link.timestamp(), link.targetTimestamp()) {
                    return;
                }
                crate::draw::with_frame(|| {
                    tick(link.timestamp());
                    if let Ok(after) = after.try_borrow() {
                        if let Some(f) = after.as_ref() {
                            f();
                        }
                    }
                });
            }
        });
        let screen = NSScreen::mainScreen(mtm).or_else(|| NSScreen::screens(mtm).iter().next()).expect("no screen");
        let link = Self::display_link(&screen, &target);
        FrameClock { link, target, screen }
    }

    fn display_link(screen: &NSScreen, target: &Target) -> Retained<CADisplayLink> {
        let link = unsafe { screen.displayLinkWithTarget_selector(target, sel!(fire:)) };
        unsafe { link.addToRunLoop_forMode(&NSRunLoop::mainRunLoop(), NSRunLoopCommonModes) };
        crate::idle::register(&link);
        link
    }
}

impl Drop for FrameClock {
    fn drop(&mut self) {
        self.link.invalidate();
    }
}
