//! The core's `MenuEntry` rows as a native NSMenu.

use objc2::rc::Retained;
use objc2::{sel, MainThreadMarker};
use objc2_app_kit::{NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSPoint, NSString};
use overlay_core::platform::{MenuEntry, MenuKind};

use crate::util::Target;

pub fn make_menu(mtm: MainThreadMarker, entries: &[MenuEntry]) -> Retained<NSMenu> {
    let menu = NSMenu::new(mtm);
    // Rows enable themselves through their action; without this a label would not be greyed.
    menu.setAutoenablesItems(false);
    for e in entries {
        match &e.kind {
            MenuKind::Separator => menu.addItem(&NSMenuItem::separatorItem(mtm)),
            MenuKind::Label => {
                let item = new_item(mtm, &e.title, None, "");
                item.setEnabled(false);
                menu.addItem(&item);
            }
            MenuKind::Action(run) => {
                let key = e.shortcut.as_deref().unwrap_or("");
                let item = new_item(mtm, &e.title, Some(sel!(fire:)), key);
                if e.shortcut.as_deref() == Some(" ") {
                    item.setKeyEquivalentModifierMask(NSEventModifierFlags::empty());
                }
                let run = run.clone();
                let target = Target::new(mtm, move |_| {
                    run();
                    crate::idle::wake();
                });
                unsafe { item.setTarget(Some(&target)) };
                // SAFETY: the represented object is only retained by the item.
                unsafe { item.setRepresentedObject(Some(&target)) };
                if e.checked {
                    item.setState(NSControlStateValueOn);
                }
                menu.addItem(&item);
            }
        }
    }
    menu
}

fn new_item(mtm: MainThreadMarker, title: &str, action: Option<objc2::runtime::Sel>, key: &str) -> Retained<NSMenuItem> {
    unsafe {
        NSMenuItem::initWithTitle_action_keyEquivalent(mtm.alloc(), &NSString::from_str(title), action, &NSString::from_str(key))
    }
}

/// Where a popped-up menu goes.
pub enum MenuAt<'a> {
    /// At the pointer, for a right click.
    Click(&'a NSEvent),
    /// With its top left here, in the view's own (unflipped) coordinates.
    Point(NSPoint),
}

/// Pops the menu up in `view`. Spins the run loop until it closes, so callers must not hold a controller borrow.
pub fn show_menu(mtm: MainThreadMarker, entries: &[MenuEntry], view: &NSView, at: MenuAt) {
    let menu = make_menu(mtm, entries);
    match at {
        MenuAt::Click(event) => NSMenu::popUpContextMenu_withEvent_forView(&menu, event, view),
        MenuAt::Point(p) => {
            menu.popUpMenuPositioningItem_atLocation_inView(None, p, Some(view));
        }
    }
}
