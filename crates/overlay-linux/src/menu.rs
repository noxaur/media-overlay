//! A popup menu from the core's rows (`MenuEntry`), shared by the record's context menu and the drawn panels.

use std::cell::RefCell;

use gtk4::prelude::*;
use gtk4::gdk;
use overlay_core::geom::Point;
use overlay_core::platform::{MenuEntry, MenuKind};

/// Opens `entries` as a popover on `parent`, pointing at `at` (the parent's own coordinates), in place of the one
/// `slot` holds. `closed` runs when it is closed (not when the old one is replaced).
pub fn replace(slot: &RefCell<Option<gtk4::Popover>>, parent: &impl IsA<gtk4::Widget>, entries: &[MenuEntry], at: Point, closed: impl Fn() + 'static) {
    if let Some(old) = slot.borrow_mut().take() {
        old.unparent();
    }
    *slot.borrow_mut() = Some(popup(parent, entries, at, closed));
}

/// Closes the popover `slot` holds, if any, so its `closed` runs.
pub fn close(slot: &RefCell<Option<gtk4::Popover>>) {
    if let Some(pop) = slot.borrow_mut().take() {
        pop.popdown();
        pop.unparent();
    }
}

fn popup(parent: &impl IsA<gtk4::Widget>, entries: &[MenuEntry], at: Point, closed: impl Fn() + 'static) -> gtk4::Popover {
    let pop = gtk4::Popover::new();
    let list = gtk4::Box::new(gtk4::Orientation::Vertical, 0);
    list.add_css_class("menu");
    for e in entries {
        match e.kind {
            MenuKind::Separator => list.append(&gtk4::Separator::new(gtk4::Orientation::Horizontal)),
            MenuKind::Label => {
                let l = gtk4::Label::new(Some(&e.title));
                l.add_css_class("dim-label");
                l.set_xalign(0.0);
                l.set_margin_start(10);
                l.set_margin_end(10);
                l.set_margin_top(4);
                l.set_margin_bottom(4);
                list.append(&l);
            }
            MenuKind::Action(_) => list.append(&button(&pop, e)),
        }
    }
    pop.set_child(Some(&list));
    pop.set_has_arrow(false);
    pop.set_parent(parent);
    pop.set_pointing_to(Some(&gdk::Rectangle::new(at.x as i32, at.y as i32, 1, 1)));
    pop.set_position(gtk4::PositionType::Bottom);
    pop.connect_closed(move |_| closed());
    pop.popup();
    pop
}

fn button(pop: &gtk4::Popover, e: &MenuEntry) -> gtk4::Button {
    let row = gtk4::Box::new(gtk4::Orientation::Horizontal, 28);
    let title = gtk4::Label::new(Some(&e.title));
    title.set_ellipsize(gtk4::pango::EllipsizeMode::End);
    title.set_max_width_chars(28);
    title.set_xalign(0.0);
    title.set_hexpand(true);
    row.append(&title);
    if e.checked {
        row.append(&gtk4::Image::from_icon_name("object-select-symbolic"));
    }
    if let Some(s) = &e.shortcut {
        let hint = gtk4::Label::new(Some(&if s == " " { "Space".to_string() } else { s.to_uppercase() }));
        hint.add_css_class("dim-label");
        row.append(&hint);
    }
    let button = gtk4::Button::new();
    button.set_child(Some(&row));
    button.add_css_class("flat");
    let (pop, entry) = (pop.clone(), e.clone());
    button.connect_clicked(move |_| {
        pop.popdown();
        entry.activate();
    });
    button
}
