//! The core's `MenuEntry` rows as a native NSMenu.

use objc2::rc::Retained;
use objc2::runtime::AnyObject;
use objc2::{define_class, msg_send, sel, DefinedClass, MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSMenu, NSMenuItem, NSView};
use objc2_foundation::{NSObject, NSObjectProtocol, NSPoint, NSString};
use overlay_core::platform::{Action, MenuEntry, MenuKind};

pub struct ActionIvars {
    run: Action,
}

define_class!(
    // The target of one menu row. NSMenuItem holds its target weakly, so the item keeps it as its represented object.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "MOMenuAction"]
    #[ivars = ActionIvars]
    struct MenuAction;

    unsafe impl NSObjectProtocol for MenuAction {}

    impl MenuAction {
        #[unsafe(method(fire:))]
        fn fire(&self, _sender: Option<&AnyObject>) {
            (self.ivars().run)();
        }
    }
);

impl MenuAction {
    fn new(mtm: MainThreadMarker, run: Action) -> Retained<Self> {
        let this = mtm.alloc::<Self>().set_ivars(ActionIvars { run });
        unsafe { msg_send![super(this), init] }
    }
}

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
                let target = MenuAction::new(mtm, run.clone());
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

/// Pops the menu at the pointer for a right click in `view`. Spins the run loop until it closes, so callers
/// must not hold a controller borrow.
pub fn pop_up_context_menu(mtm: MainThreadMarker, entries: &[MenuEntry], event: &NSEvent, view: &NSView) {
    let menu = make_menu(mtm, entries);
    NSMenu::popUpContextMenu_withEvent_forView(&menu, event, view);
}

/// Pops the menu with its top left at `at`, given in `view`'s own (unflipped) coordinates.
pub fn show_menu_at(mtm: MainThreadMarker, entries: &[MenuEntry], view: &NSView, at: NSPoint) {
    let menu = make_menu(mtm, entries);
    menu.popUpMenuPositioningItem_atLocation_inView(None, at, Some(view));
}
