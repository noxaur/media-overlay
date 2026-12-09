//! The macOS composition root: builds the platform, the model and the controller, and draws the scenes
//! after every controller frame.

use std::cell::RefCell;
use std::rc::{Rc, Weak};

use objc2_app_kit::{NSApplication, NSApplicationActivationPolicy, NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua};
use overlay_gpu::{Output, Presented, Renderer};
use overlay_core::geom::{Size, Vector};
use overlay_core::platform::window_size;
use overlay_core::{
    ControllerRef, FeatureFlag, FeatureFlags, NullMedia, OutputVolume, OverlayController, Model, OverlaySurface, Platform,
    SilentAudio,
};
use overlay_draw::menubar::{draw_icon, MenubarPanel, ICON_SIZE};
use overlay_draw::scene::draw_overlay;
use overlay_draw::settings::SettingsView;
use overlay_draw::{Canvas, Response, ViewEvent};
use overlay_mac::{CanvasContent, MacPlatform, MacSurface, SystemVolume, ViewContent};

pub fn main() {
    let args: Vec<String> = std::env::args().collect();
    let after = |flag: &str| args.iter().position(|a| a == flag).and_then(|i| args.get(i + 1)).cloned();

    if let Some(path) = after("--render-icon") {
        render_icon(&path);
        return;
    }
    if let Some(path) = after("--render-scene") {
        render_scene(&path);
        return;
    }
    if args.iter().any(|a| a == "--print-volume") {
        // Reads the system output volume the deck's knob turns (read-only).
        match SystemVolume::new().level() {
            Some(v) => println!("{v:.3}"),
            None => println!("no volume control on this output"),
        }
        return;
    }
    run();
}

/// The renderer for drawing to files, or the reason there is none (and the process ends).
fn renderer() -> Renderer {
    Renderer::new().unwrap_or_else(|e| {
        eprintln!("media-overlay: can't draw without a GPU: {e}");
        std::process::exit(1);
    })
}

/// The 1024 px app icon, drawn by the same code as the rest of the app.
fn render_icon(path: &str) {
    let size = 1024.0;
    let img = renderer().render_image(size, size, 1.0, |c| overlay_draw::icon::draw_app_icon(c, size)).expect("draw the icon");
    img.write_png(std::path::Path::new(path)).expect("write the icon");
}

/// A default model ticked a few frames, composited as the overlay shows it: for headless checks of the scenes.
fn render_scene(path: &str) {
    let mut model = Model::new(Rc::new(NullMedia), Rc::new(SilentAudio));
    // MO_FLAG_vinyl=0 and friends pick the look.
    model.apply_style_flags();
    for _ in 0..30 {
        model.tick(1.0 / 60.0, Vector::ZERO, None, None);
    }
    let size = window_size();
    let frame = renderer().frame(size, 2.0, &Output::Pixels, |comp| {
        draw_overlay(&model, comp, size);
        true
    });
    let img = match frame {
        Ok(Some(Presented::Pixels(img))) => img,
        Ok(_) => panic!("draw the scene: no picture"),
        Err(e) => panic!("draw the scene: {e}"),
    };
    img.write_png(std::path::Path::new(path)).expect("write the scene");
}

/// The controller isn't built yet when the views that read it are, so they reach it through this.
type Slot = Rc<RefCell<Weak<RefCell<OverlayController>>>>;

/// Reads the controller, unless it is gone or mid-frame (a draw that lands then is skipped; the next frame draws again).
fn read<R>(slot: &Slot, f: impl FnOnce(&OverlayController) -> R) -> Option<R> {
    let ctl = slot.borrow().upgrade()?;
    let guard = ctl.try_borrow().ok()?;
    Some(f(&guard))
}

fn write<R>(slot: &Slot, f: impl FnOnce(&mut OverlayController) -> R) -> Option<R> {
    let ctl = slot.borrow().upgrade()?;
    let mut guard = ctl.try_borrow_mut().ok()?;
    Some(f(&mut guard))
}

/// The menu bar icon: the record, drawn from the model.
struct IconContent(Slot);

impl CanvasContent for IconContent {
    fn size(&self) -> Size {
        ICON_SIZE
    }
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        read(&self.0, |c| draw_icon(canvas, &c.model, ICON_SIZE, dark));
    }
}

/// The dropdown card.
struct PanelContent {
    ctl: Slot,
    card: RefCell<MenubarPanel>,
}

impl CanvasContent for PanelContent {
    fn size(&self) -> Size {
        self.card.borrow().size()
    }
    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        read(&self.ctl, |c| {
            if let Ok(mut card) = self.card.try_borrow_mut() {
                card.draw(canvas, &c.model, dark);
            }
        });
    }
    fn event(&self, e: ViewEvent) -> Response {
        write(&self.ctl, |c| match self.card.try_borrow_mut() {
            Ok(mut card) => card.event(e, &mut c.model),
            Err(_) => Response::default(),
        })
        .unwrap_or_default()
    }
}

fn run() {
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    // Everything is drawn on the GPU: without one there is nothing to show, so say so and stop.
    match overlay_mac::start_renderer() {
        Ok(gpu) => {
            if std::env::var_os("MO_DEBUG").is_some() || std::env::var_os("MO_FRAME_STATS").is_some() {
                eprintln!("media-overlay: drawing with Vulkan on {gpu}");
            }
        }
        Err(e) => {
            eprintln!("media-overlay: can't draw without a GPU: {e}");
            overlay_mac::alert("Media Overlay can't start", &format!("It draws with the GPU (Vulkan, through MoltenVK), and none could be used:\n\n{e}"));
            return;
        }
    }

    let platform = Rc::new(MacPlatform::new());
    let slot: Slot = Rc::new(RefCell::new(Weak::new()));

    let mut model = Model::new(platform.make_media(), platform.make_audio());
    model.flags = Rc::new(FeatureFlags::new(platform.preferences()));
    let flags = model.flags.clone();

    platform.set_status_icon(Rc::new(IconContent(slot.clone())));
    platform.set_status_panel(Rc::new(PanelContent { ctl: slot.clone(), card: RefCell::new(MenubarPanel::new()) }));
    let f = flags.clone();
    platform.set_prefers_glass(move || f.is_on(FeatureFlag::LIQUID_GLASS));
    platform.set_settings(ViewContent::new(SettingsView::new(flags.clone())));
    // The settings page redraws when a flag changes, wherever it changed.
    let weak_platform = Rc::downgrade(&platform);
    let _watch = flags.observe(move || {
        if let Some(p) = weak_platform.upgrade() {
            p.redraw_settings();
        }
    });

    let size = window_size();
    let surface = Rc::new(MacSurface::new(size));

    // After every controller frame: redraw the scene, the menu bar icon and the card from the model.
    {
        let (surface, slot, weak_platform) = (surface.clone(), slot.clone(), Rc::downgrade(&platform));
        platform.set_after_frame(Box::new(move || {
            // The icon and the card first, so they go to the GPU in the same batch as the scene.
            if let Some(p) = weak_platform.upgrade() {
                p.redraw_status_icon();
                p.redraw_status_panel();
            }
            if surface.is_visible() {
                let t0 = std::time::Instant::now();
                read(&slot, |c| surface.render(|comp| draw_overlay(&c.model, comp, size)));
                frame_stats(t0.elapsed());
            }
        }));
    }

    let controller: ControllerRef = OverlayController::new(model, platform.clone(), surface.clone());
    *slot.borrow_mut() = Rc::downgrade(&controller);

    // For screenshots: MO_OPEN_SETTINGS=1, or =light / =dark to force the look.
    if let Ok(look) = std::env::var("MO_OPEN_SETTINGS") {
        let p = platform.clone();
        platform.run_after(
            0.2,
            Box::new(move || {
                let name = match look.as_str() {
                    "light" => Some(unsafe { NSAppearanceNameAqua }),
                    "dark" => Some(unsafe { NSAppearanceNameDarkAqua }),
                    _ => None,
                };
                if let Some(name) = name {
                    NSApplication::sharedApplication(objc2::MainThreadMarker::new().expect("main thread"))
                        .setAppearance(NSAppearance::appearanceNamed(name).as_deref());
                }
                p.open_settings();
            }),
        );
    }

    app.run();
    // Dropped only when the app quits.
    drop(controller);
}

#[allow(dead_code)]
fn _assert_surface(_: &dyn OverlaySurface, _: &dyn Platform) {}

/// With `MO_FRAME_STATS` set: frames per second and the average time to draw one, every two seconds.
fn frame_stats(took: std::time::Duration) {
    use std::cell::Cell;
    thread_local! {
        static ON: bool = std::env::var_os("MO_FRAME_STATS").is_some();
        static WINDOW: Cell<(Option<std::time::Instant>, u32, f64)> = const { Cell::new((None, 0, 0.0)) };
    }
    if !ON.with(|on| *on) {
        return;
    }
    WINDOW.with(|w| {
        let (start, n, sum) = w.get();
        let start = start.unwrap_or_else(std::time::Instant::now);
        let (n, sum) = (n + 1, sum + took.as_secs_f64() * 1000.0);
        let span = start.elapsed().as_secs_f64();
        if span >= 2.0 {
            eprintln!("frames {:.0}/s, drawing {:.2} ms each", n as f64 / span, sum / n as f64);
            w.set((Some(std::time::Instant::now()), 0, 0.0));
        } else {
            w.set((Some(start), n, sum));
        }
    });
}
