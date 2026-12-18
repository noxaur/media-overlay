//! What the macOS and Linux composition roots share: the command line, the controller slot the drawn views read
//! through, the menu bar icon and the dropdown card as content, and the model the headless renders draw.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use overlay_core::geom::{Size, Vector};
use overlay_core::{
    ControllerRef, FeatureFlags, FlagWatch, Model, NullMedia, OverlayController, OverlaySurface, Platform, SilentAudio,
};
use overlay_draw::compose::ViewContent;
use overlay_draw::menubar::{draw_icon, MenubarPanel, ICON_SIZE};
use overlay_draw::{Canvas, Response, ViewEvent};

/// Whether `name` is on the command line.
pub fn flag(name: &str) -> bool {
    std::env::args().any(|a| a == name)
}

/// The argument after `name` on the command line.
pub fn after(name: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// A default model ticked a few frames, as the headless renders draw it.
pub fn fresh_model() -> Model {
    let mut model = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    // MO_FLAG_vinyl=0 and friends pick the look.
    model.apply_style_flags();
    for _ in 0..30 {
        model.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    // Allow reproducible headless pixel comparisons across wall-clock times.
    if flag("--fixed-light") {
        model.light = overlay_core::Lighting::default();
    }
    model
}

/// A model on the platform's player and audio, with the flags kept in its preferences.
pub fn new_model(platform: &dyn Platform) -> (Model, Rc<FeatureFlags>) {
    let mut model = Model::new(platform.make_media(), platform.make_audio());
    model.flags = Rc::new(FeatureFlags::for_platform(platform));
    let flags = model.flags.clone();
    (model, flags)
}

/// Redraws the settings page when a flag changes, wherever it changed, for as long as the watch lives.
pub fn redraw_settings_on_change<P: 'static>(flags: &FeatureFlags, platform: &Rc<P>, redraw: fn(&P)) -> FlagWatch {
    let weak = Rc::downgrade(platform);
    flags.observe(move || {
        if let Some(p) = weak.upgrade() {
            redraw(&p);
        }
    })
}

/// Starts the controller and points the views that read it at it.
pub fn start_controller<P: Platform + 'static, S: OverlaySurface + 'static>(
    model: Model,
    platform: &Rc<P>,
    surface: &Rc<S>,
    slot: &Slot,
) -> ControllerRef {
    let controller = OverlayController::new(model, platform.clone(), surface.clone());
    *slot.borrow_mut() = Rc::downgrade(&controller);
    controller
}

/// The controller isn't built yet when the views that read it are, so they reach it through this.
pub type Slot = Rc<RefCell<Weak<RefCell<OverlayController>>>>;

pub fn new_slot() -> Slot {
    Rc::new(RefCell::new(Weak::new()))
}

/// Reads the controller, unless it is gone or mid-frame (a draw that lands then is skipped; the next frame draws again).
pub fn read<R>(slot: &Slot, f: impl FnOnce(&OverlayController) -> R) -> Option<R> {
    let ctl = slot.borrow().upgrade()?;
    let guard = ctl.try_borrow().ok()?;
    Some(f(&guard))
}

fn write<R>(slot: &Slot, f: impl FnOnce(&mut OverlayController) -> R) -> Option<R> {
    let ctl = slot.borrow().upgrade()?;
    let mut guard = ctl.try_borrow_mut().ok()?;
    Some(f(&mut guard))
}

/// The menu bar (or tray) icon: the record, drawn from the model.
pub struct Icon(pub Slot);

impl ViewContent for Icon {
    fn size(&self) -> Size {
        ICON_SIZE
    }

    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        read(&self.0, |c| draw_icon(canvas, &c.model, ICON_SIZE, dark));
    }
}

/// The dropdown card, drawn from the model and fed the pointer.
pub struct Card {
    ctl: Slot,
    card: RefCell<MenubarPanel>,
}

impl Card {
    pub fn new(ctl: Slot) -> Card {
        Card { ctl, card: RefCell::new(MenubarPanel::new()) }
    }

    #[cfg(target_os = "macos")]
    pub fn animating(&self) -> bool {
        self.card.try_borrow().is_ok_and(|card| card.animating())
    }

    /// Draws the card, after `backdrop` has drawn what it sits on.
    pub fn draw_over(&self, canvas: &mut dyn Canvas, dark: bool, backdrop: impl FnOnce(&mut dyn Canvas, Size)) {
        read(&self.ctl, |c| {
            if let Ok(mut card) = self.card.try_borrow_mut() {
                backdrop(canvas, card.size());
                card.draw(canvas, &c.model, dark);
            }
        });
    }

}

impl ViewContent for Card {
    fn size(&self) -> Size {
        self.card.borrow().size()
    }

    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        self.draw_over(canvas, dark, |_, _| {});
    }

    fn event(&self, e: ViewEvent) -> Response {
        write(&self.ctl, |c| match self.card.try_borrow_mut() {
            Ok(mut card) => card.event(e, &mut c.model),
            Err(_) => Response::default(),
        })
        .unwrap_or_default()
    }
}
