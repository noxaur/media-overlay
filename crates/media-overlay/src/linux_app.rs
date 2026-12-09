//! The Linux composition root: the shared core on MPRIS and the PipeWire monitor, drawn with Cairo in a
//! layer-shell overlay, with a tray icon. Without a display (or layer-shell) it falls back to the terminal.
//!
//!   MediaOverlay                    the floating record
//!   MediaOverlay --capabilities     what this desktop allows and what works
//!   MediaOverlay --terminal         now playing + spectrum in the terminal; p, n, b, f, r, q then Enter
//!   MediaOverlay --render-scene f   draw the default scene to a PNG, with no display (for checking the drawing)
//!   MediaOverlay --render-icon f    the same for the tray icon, large
//!   MediaOverlay --render-settings f / --render-card f   the settings page and the dropdown card, to PNGs

use std::cell::RefCell;
use std::rc::Rc;

use overlay_core::geom::{Size, Vector};
use overlay_core::metrics::DISC_DIAMETER;
use overlay_core::platform::window_size;
use overlay_core::{ControllerRef, Dock, DockingPolicy, FeatureFlag, FeatureFlags, Model, OverlayController, Platform, Point};
use overlay_draw::menubar::{draw_icon, MenubarPanel, ICON_SIZE};
use overlay_draw::settings::SettingsView;
use overlay_draw::scene::draw_overlay;
use overlay_draw::{Canvas, Response, ViewEvent};
use overlay_linux::surface::SceneFn;
use overlay_linux::{mainloop, render, runtime, terminal, LayerSurface, LinuxPlatform, TrayContent, ViewContent, ViewOf};

use crate::common::{after, flag, fresh_model, new_slot, read, Card, Icon};

pub fn main() {
    if let Some(path) = after("--render-scene") {
        render_scene(&path);
        return;
    }
    if let Some(path) = after("--render-icon") {
        render_icon(&path);
        return;
    }
    if let Some(path) = after("--render-settings") {
        render_settings(&path);
        return;
    }
    if let Some(path) = after("--render-card") {
        render_card(&path);
        return;
    }

    let gui = !flag("--terminal") && runtime::start();
    if gui {
        runtime::reexec_with_layer_shell_preloaded();
    }
    let platform = LinuxPlatform::new();
    if flag("--capabilities") {
        report(&platform);
        return;
    }
    if !gui {
        if !flag("--terminal") {
            println!("No Wayland or X11 display with layer-shell here, so the record plays in the terminal.\n");
        }
        run_in_terminal(&platform);
        return;
    }
    run_overlay(platform);
}

// MARK: scenes

/// Writes a render to `path`, or says why it couldn't and ends the process.
fn write_or_exit(path: &str, result: Result<(), String>) {
    if let Err(e) = result {
        eprintln!("media-overlay: could not write {path}: {e}");
        std::process::exit(1);
    }
}

/// A default model ticked a few frames, composited as the overlay shows it: for headless checks of the scenes.
fn render_scene(path: &str) {
    let model = fresh_model();
    let size = window_size();
    write_or_exit(path, render::write_scene_png(path, size, 2.0, |comp| draw_overlay(&model, comp, size)));
}

/// The tray icon at 16x, on its own: the record with its loop, as the menu bar draws it.
fn render_icon(path: &str) {
    let mut model = fresh_model();
    model.menubar_icon_opacity = 1.0;
    write_or_exit(path, render::write_png(path, (ICON_SIZE.width, ICON_SIZE.height), 16.0, |c| draw_icon(c, &model, ICON_SIZE, true)));
}

/// The settings page, drawn on its own.
fn render_settings(path: &str) {
    use overlay_draw::View;
    let flags = Rc::new(FeatureFlags::new(Rc::new(overlay_core::MemoryPreferences::new())));
    let mut view = SettingsView::new(flags);
    let size = view.size();
    write_or_exit(path, render::write_png(path, (size.width, size.height), 2.0, |c| view.draw(c, true)));
}

/// The dropdown card, drawn on its own.
fn render_card(path: &str) {
    let model = fresh_model();
    let mut card = MenubarPanel::new();
    let size = card.size();
    let dark = std::env::var_os("MO_LIGHT").is_none();
    write_or_exit(
        path,
        render::write_png(path, (size.width, size.height), 2.0, |c| {
            draw_card_backdrop(c, size, dark, false);
            card.draw(c, &model, dark)
        }),
    );
}

// MARK: overlay

impl TrayContent for Icon {
    fn size(&self) -> Size {
        self.size()
    }

    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        self.draw(canvas, dark);
    }

    fn tooltip(&self) -> (String, String) {
        read(&self.0, |c| {
            let info = &c.model.info;
            let player = c.model.deck.media.app_name().map(|a| format!(" \u{b7} {a}")).unwrap_or_default();
            (info.title.clone(), format!("{}{player}", info.artist))
        })
        .unwrap_or_default()
    }
}

/// What the card sits on. macOS blurs the screen behind it; here it is a rounded sheet of its own, with an edge.
fn draw_card_backdrop(canvas: &mut dyn Canvas, size: Size, dark: bool, frosted: bool) {
    use overlay_core::geom::Rect;
    use overlay_draw::{Color, FillRule, Paint, Path};
    let radius = 22.0;
    // Over a blur it can be thin; over nothing it has to stand on its own.
    let a = if frosted { 0.8 } else { 0.97 };
    let (bg, edge) = if dark { (Color::rgba(0.12, 0.12, 0.14, a), Color::white(1.0, 0.14)) } else { (Color::rgba(0.97, 0.97, 0.98, a), Color::white(0.0, 0.14)) };
    let outer = Rect::new(0.0, 0.0, size.width, size.height);
    canvas.fill(&Path::rounded_rect(outer, radius, true), FillRule::NonZero, &Paint::Solid(bg));
    let mut ring = Path::rounded_rect(outer, radius, true);
    ring.els.extend(Path::rounded_rect(Rect::new(1.0, 1.0, size.width - 2.0, size.height - 2.0), radius - 1.0, true).els);
    canvas.fill(&ring, FillRule::EvenOdd, &Paint::Solid(edge));
}

/// The dropdown card under the tray icon.
struct PanelContent {
    card: Card,
    /// Whether the compositor blurs what is behind the card (the Hyprland rule is on).
    frosted: Box<dyn Fn() -> bool>,
}

impl ViewContent for PanelContent {
    fn size(&self) -> Size {
        self.card.size()
    }

    fn draw(&self, canvas: &mut dyn Canvas, dark: bool) {
        self.card.draw(canvas, dark, |c, size| draw_card_backdrop(c, size, dark, (self.frosted)()));
    }

    fn event(&self, e: ViewEvent) -> Response {
        self.card.event(e)
    }
}

fn run_overlay(platform: Rc<LinuxPlatform>) {
    let mut model = Model::new(platform.make_media(), platform.make_audio());
    model.flags = Rc::new(FeatureFlags::new(platform.preferences()));
    let flags = model.flags.clone();
    let slot = new_slot();

    // Everything is drawn on the GPU: without one, the record plays in the terminal.
    if !overlay_linux::gpu::active() {
        println!("No Vulkan GPU to draw the record with, so it plays in the terminal.\n");
        run_in_terminal(&platform);
        return;
    }

    let size = window_size();
    let scene: SceneFn = {
        let slot = slot.clone();
        Box::new(move |comp| read(&slot, |c| draw_overlay(&c.model, comp, size)).is_some())
    };
    let Some(surface) = LayerSurface::new(&platform, size, scene) else {
        println!("This session has no wlr-layer-shell, so the record plays in the terminal.\n");
        run_in_terminal(&platform);
        return;
    };

    // Clicks reach the window only where the core says the record is.
    {
        let slot = slot.clone();
        surface.set_hit_test(Rc::new(move |p: Point| read(&slot, |c| c.hit(p)).unwrap_or(false)));
    }
    platform.set_disc_hit_radius(DISC_DIAMETER / 2.0 * 1.18);
    platform.set_tray_content(Rc::new(Icon(slot.clone())));
    let frosted: Box<dyn Fn() -> bool> = {
        let (p, f) = (platform.clone(), flags.clone());
        Box::new(move || p.hyprland().is_some() && f.is_on(FeatureFlag::HYPRLAND_RULES))
    };
    platform.set_status_panel(Rc::new(PanelContent { card: Card::new(slot.clone()), frosted }));
    platform.set_settings(ViewOf::new(SettingsView::new(flags.clone())));
    // The settings page redraws when a flag changes, wherever it changed.
    let _settings_watch = {
        let weak = Rc::downgrade(&platform);
        flags.observe(move || {
            if let Some(p) = weak.upgrade() {
                p.redraw_settings();
            }
        })
    };
    // After every controller frame: ask for a new picture of the scene.
    {
        let surface = Rc::downgrade(&surface);
        platform.set_after_frame(Rc::new(move || {
            if let Some(s) = surface.upgrade() {
                s.redraw();
            }
        }));
    }

    // Turning the flag off only stops the rule being added: one already added stays until Hyprland reloads.
    let applied = Rc::new(std::cell::Cell::new(false));
    let apply_rules = {
        let (platform, flags, applied) = (platform.clone(), flags.clone(), applied.clone());
        move || {
            if applied.get() || !flags.is_on(FeatureFlag::HYPRLAND_RULES) {
                return;
            }
            applied.set(true);
            for line in platform.apply_hyprland_rules() {
                if std::env::var_os("MO_DEBUG").is_some() {
                    eprintln!("layerrule {line}");
                }
            }
        }
    };
    apply_rules();
    let _watch = flags.observe(apply_rules);

    let controller: ControllerRef = OverlayController::new(model, platform.clone(), surface.clone());
    *slot.borrow_mut() = Rc::downgrade(&controller);

    // For screenshots: MO_OPEN_SETTINGS=1.
    if std::env::var_os("MO_OPEN_SETTINGS").is_some() {
        let p = platform.clone();
        platform.run_after(0.3, Box::new(move || p.open_settings()));
    }

    mainloop::run();
    // Dropped only when the app quits.
    drop(controller);
}

// MARK: capabilities

fn report(platform: &Rc<LinuxPlatform>) {
    println!("Media Overlay on {}\n", platform.desktop);
    println!("The desktop allows:\n{}\n", indent(&platform.desktop.allowed().to_string()));
    let caps = platform.capabilities();
    println!("Working in this build:\n{}\n", indent(&caps.to_string()));
    let policy = DockingPolicy::new(caps);
    let homes: Vec<&str> = [("floating", Dock::Free), ("tucked into an edge", Dock::Left), ("in the tray", Dock::Menubar)]
        .into_iter()
        .filter(|(_, d)| policy.allows(*d))
        .map(|(n, _)| n)
        .collect();
    println!("Homes the record can have here: {}", homes.join(", "));
    if let Some(h) = platform.hyprland() {
        println!("\nHyprland IPC: {}", h.socket_path.display());
        for s in platform.screen_space().screens() {
            let m = &s.monitor;
            let f = m.logical_frame();
            println!(
                "  {}{}: {}\u{d7}{} at {},{}, scale {}, bar {} px",
                m.name,
                if m.focused { " (focused)" } else { "" },
                f.width as i64,
                f.height as i64,
                m.x as i64,
                m.y as i64,
                m.scale,
                m.insets().1 as i64
            );
        }
    }
}

fn indent(text: &str) -> String {
    text.lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
}

// MARK: terminal

fn run_in_terminal(platform: &Rc<LinuxPlatform>) {
    report(platform);
    println!();
    let model = Rc::new(RefCell::new(Model::new(platform.make_media(), platform.make_audio())));
    let last = Rc::new(std::cell::Cell::new(0.0f64));
    {
        let (model, last) = (model.clone(), last.clone());
        platform.start_frame_clock(Box::new(move |t| {
            let dt = if last.get() == 0.0 { 1.0 / 60.0 } else { t - last.get() };
            last.set(t);
            let mut m = model.borrow_mut();
            m.tick(dt, Vector::ZERO, None, None);
            if (t * 60.0) as i64 % 4 == 0 {
                use std::io::Write;
                let mut out = std::io::stdout();
                let _ = write!(out, "\r\x1b[2K{}", terminal::status_line(&m));
                let _ = out.flush();
            }
        }));
    }
    mainloop::stdin_lines(move |line| {
        let Some(cmd) = terminal::parse(&line) else { return true };
        if terminal::apply(cmd, &model.borrow()) {
            println!();
            mainloop::quit();
            return false;
        }
        true
    });
    mainloop::run();
}
