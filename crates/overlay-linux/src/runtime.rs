//! GTK on the main thread, with the GLib main loop under everything else.

use std::cell::Cell;

use crate::mainloop;

thread_local! {
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

/// Initialises GTK. False when there is no display to connect to.
pub fn start() -> bool {
    if started() {
        return true;
    }
    if gtk4::init().is_err() {
        return false;
    }
    mainloop::init();
    install_style();
    STARTED.with(|s| s.set(true));
    true
}

pub fn started() -> bool {
    STARTED.with(Cell::get)
}

/// The overlay window has no frame, shadow or background of its own: the record is all that shows.
#[allow(deprecated)]
fn install_style() {
    let Some(display) = gtk4::gdk::Display::default() else { return };
    let css = gtk4::CssProvider::new();
    // load_from_data works on every GTK 4; load_from_string needs 4.12.
    // GTK's drop highlight would outline the entire transparent layer around the record.
    css.load_from_data("
        window.media-overlay { background: transparent; box-shadow: none; }
        window.media-overlay .spotify-drop { transition: filter 120ms ease-out; }
        window.media-overlay .spotify-drop:drop(active) {
            outline: none;
            box-shadow: none;
            border-color: transparent;
            filter: blur(5px);
        }
    ");
    gtk4::style_context_add_provider_for_display(&display, &css, gtk4::STYLE_PROVIDER_PRIORITY_APPLICATION);
}

/// libgtk4-layer-shell has to come before libwayland-client in the link order (it shims some of its calls),
/// and Rust doesn't let us say so. When the loader got it wrong, running again with it preloaded fixes that.
/// Returns only when no re-exec was needed or possible.
pub fn reexec_with_layer_shell_preloaded() {
    use std::os::unix::process::CommandExt;
    const MARK: &str = "MEDIA_OVERLAY_PRELOADED";
    if std::env::var_os(MARK).is_some() || !started() || crate::layer_shell::is_supported() {
        return;
    }
    // Only a Wayland session that has a layer-shell compositor can gain anything.
    let desktop = crate::desktop::LinuxDesktop::detect_current(false);
    if desktop.session != crate::desktop::Session::Wayland || !desktop.shell.has_layer_shell() {
        return;
    }
    let Ok(exe) = std::env::current_exe() else { return };
    let preload = match std::env::var("LD_PRELOAD") {
        Ok(p) if !p.is_empty() => format!("libgtk4-layer-shell.so {p}"),
        _ => "libgtk4-layer-shell.so".to_string(),
    };
    let err = std::process::Command::new(exe).args(std::env::args_os().skip(1)).env(MARK, "1").env("LD_PRELOAD", preload).exec();
    eprintln!("media-overlay: could not restart with layer-shell preloaded: {err}");
}
