//! The macOS composition root: builds the platform, the model and the controller, and draws the scenes
//! after every controller frame.

use std::rc::Rc;

use objc2_app_kit::{NSAppearance, NSAppearanceNameAqua, NSAppearanceNameDarkAqua, NSApplication, NSApplicationActivationPolicy};
use overlay_core::platform::window_size;
use overlay_core::{FeatureFlag, OutputVolume, OverlaySurface as _, Platform as _};
use overlay_draw::scene::draw_overlay;
use overlay_draw::settings::SettingsView;
#[cfg(not(feature = "software-mac"))]
use overlay_gpu::{Output, Presented, Renderer};
use overlay_mac::{MacPlatform, MacSurface, SystemVolume, ViewOf};

use crate::common::{after, flag, fresh_model, new_model, new_slot, read, redraw_settings_on_change, start_controller, Card, Icon};

pub fn main() {
    if let Some(path) = after("--render-icon") {
        render_icon(&path);
        return;
    }
    if let Some(path) = after("--render-scene") {
        render_scene(&path);
        return;
    }
    if flag("--print-volume") {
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
#[cfg(not(feature = "software-mac"))]
fn renderer() -> Renderer {
    Renderer::new().unwrap_or_else(|e| {
        eprintln!("media-overlay: can't draw without a GPU: {e}");
        std::process::exit(1);
    })
}

/// The 1024 px app icon, drawn by the same code as the rest of the app.
fn render_icon(path: &str) {
    let size = 1024.0;
    #[cfg(feature = "software-mac")]
    let img = {
        let mut canvas = overlay_raster::RasterCanvas::new(size, size, 1.);
        overlay_draw::icon::draw_app_icon(&mut canvas, size);
        canvas.into_image()
    };
    #[cfg(not(feature = "software-mac"))]
    let img = renderer()
        .render_image(size, size, 1.0, |c| overlay_draw::icon::draw_app_icon(c, size))
        .expect("draw the icon");
    img.write_png(std::path::Path::new(path)).expect("write the icon");
}

/// A default model ticked a few frames, composited as the overlay shows it: for headless checks of the scenes.
#[cfg(feature = "software-mac")]
fn render_scene(path: &str) {
    overlay_mac::snapshot(&fresh_model(), 2.)
        .write_png(std::path::Path::new(path))
        .expect("write the scene");
}

#[cfg(not(feature = "software-mac"))]
fn render_scene(path: &str) {
    let model = fresh_model();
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

fn run() {
    let mtm = objc2::MainThreadMarker::new().expect("main thread");
    let app = NSApplication::sharedApplication(mtm);
    app.setActivationPolicy(NSApplicationActivationPolicy::Accessory);

    // Everything is drawn on the GPU: without one there is nothing to show, so say so and stop.
    #[cfg(not(feature = "software-mac"))]
    match overlay_mac::start_renderer() {
        Ok(gpu) => {
            if std::env::var_os("MO_DEBUG").is_some() || std::env::var_os("MO_FRAME_STATS").is_some() {
                eprintln!("media-overlay: drawing with Vulkan on {gpu}");
            }
        }
        Err(e) => {
            eprintln!("media-overlay: can't draw without a GPU: {e}");
            overlay_mac::alert(
                "Media Overlay can't start",
                &format!("It draws with the GPU (Vulkan, through MoltenVK), and none could be used:\n\n{e}"),
            );
            return;
        }
    }

    let platform = Rc::new(MacPlatform::new());
    let slot = new_slot();

    let (model, flags) = new_model(&*platform);

    platform.set_status_icon(Rc::new(Icon(slot.clone())));
    platform.set_status_panel(Rc::new(Card::new(slot.clone())));
    let f = flags.clone();
    platform.set_prefers_glass(move || f.is_on(FeatureFlag::LIQUID_GLASS));
    let settings = ViewOf::new(SettingsView::new(flags.clone()));
    platform.set_settings(settings.clone());
    let _watch = redraw_settings_on_change(&flags, &platform, MacPlatform::redraw_settings);

    let size = window_size();
    let surface = Rc::new(MacSurface::new(size));

    // After every controller frame: redraw the scene, the menu bar icon and the card from the model.
    {
        let (surface, slot, weak_platform) = (surface.clone(), slot.clone(), Rc::downgrade(&platform));
        let icon_was_visible = std::cell::Cell::new(true);
        platform.set_after_frame(Box::new(move || {
            // The icon and the card first, so they go to the GPU in the same batch as the scene.
            if let Some(p) = weak_platform.upgrade() {
                // Clear the last visible frame once when the record leaves the menu bar.
                if let Some(visible) = read(&slot, |c| c.model.menubar_icon_opacity > 0.001) {
                    if icon_was_visible.replace(visible) || visible {
                        p.redraw_status_icon();
                    }
                }
                p.redraw_status_panel();
                if settings.0.try_borrow().is_ok_and(|view| view.animating()) {
                    p.redraw_settings();
                }
            }
            if surface.is_visible() {
                read(&slot, |c| surface.render(|comp| draw_overlay(&c.model, comp, size)));
            }
        }));
    }

    let controller = start_controller(model, &platform, &surface, &slot);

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
