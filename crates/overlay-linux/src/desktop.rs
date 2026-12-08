//! Which Linux desktop this is, and what it lets an overlay do.
//! Pure: it reads an environment map and a file-exists check, so it is testable anywhere.

use std::collections::HashMap;
use std::fmt;

use overlay_core::PlatformCapabilities;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Session {
    Wayland,
    X11,
    Unknown,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Shell {
    Hyprland,
    Sway,
    Kde,
    Gnome,
    Other(String),
    Unknown,
}

impl Shell {
    /// Speaks wlr-layer-shell, the Wayland protocol for overlays and bars that sit at a chosen spot.
    pub fn has_layer_shell(&self) -> bool {
        matches!(self, Shell::Hyprland | Shell::Sway | Shell::Kde)
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LinuxDesktop {
    pub session: Session,
    pub shell: Shell,
    /// Omarchy: Hyprland with Omarchy's own bar (a Quickshell shell since 4.x, Waybar before), both with a tray.
    pub is_omarchy: bool,
    /// A StatusNotifierWatcher is on the session bus, so a tray will show our icon
    /// (Waybar, the Omarchy shell, KDE, GNOME with the AppIndicator extension…).
    pub tray_host: bool,
}

/// Paths an Omarchy install leaves: the system package (4.x) and the older git checkout in the home folder.
const OMARCHY_PATHS: [&str; 2] = ["/usr/share/omarchy", "/.local/share/omarchy"];

impl LinuxDesktop {
    pub fn detect(env: &HashMap<String, String>, tray_host: bool, file_exists: &dyn Fn(&str) -> bool) -> LinuxDesktop {
        let get = |k: &str| env.get(k).map(String::as_str);
        let session_type = get("XDG_SESSION_TYPE").map(str::to_lowercase);
        let session = if session_type.as_deref() == Some("wayland") || (session_type.is_none() && get("WAYLAND_DISPLAY").is_some()) {
            Session::Wayland
        } else if session_type.as_deref() == Some("x11") || get("DISPLAY").is_some() {
            Session::X11
        } else {
            Session::Unknown
        };

        // XDG_CURRENT_DESKTOP is a colon list, e.g. "ubuntu:GNOME" or "KDE".
        let desktops = get("XDG_CURRENT_DESKTOP").or(get("DESKTOP_SESSION")).unwrap_or("").to_lowercase();
        let names: Vec<&str> = desktops.split(':').filter(|s| !s.is_empty()).collect();
        let shell = if get("HYPRLAND_INSTANCE_SIGNATURE").is_some() || names.contains(&"hyprland") {
            Shell::Hyprland
        } else if get("SWAYSOCK").is_some() || names.contains(&"sway") {
            Shell::Sway
        } else if names.contains(&"kde") || names.contains(&"plasma") {
            Shell::Kde
        } else if names.iter().any(|n| n.contains("gnome")) {
            Shell::Gnome
        } else if let Some(first) = names.first() {
            Shell::Other(first.to_string())
        } else {
            Shell::Unknown
        };

        let home = get("HOME").unwrap_or("");
        let omarchy = get("OMARCHY_PATH").is_some()
            || file_exists(OMARCHY_PATHS[0])
            || (!home.is_empty() && file_exists(&format!("{home}{}", OMARCHY_PATHS[1])));
        let is_omarchy = omarchy && shell == Shell::Hyprland;
        LinuxDesktop { session, shell, is_omarchy, tray_host }
    }

    /// The desktop of this process, from its environment.
    pub fn detect_current(tray_host: bool) -> LinuxDesktop {
        let env: HashMap<String, String> = std::env::vars().collect();
        LinuxDesktop::detect(&env, tray_host, &|p| std::path::Path::new(p).exists())
    }

    /// What this desktop permits, whatever this build implements.
    pub fn allowed(&self) -> PlatformCapabilities {
        let mut c = PlatformCapabilities::NONE;
        c.media_control = true; // MPRIS is everywhere
        c.system_audio = true; // PipeWire / PulseAudio monitor source
        c.click_through = self.session != Session::Unknown;
        match self.session {
            Session::X11 => {
                // X11 lets any client place itself anywhere, snoop clicks and hang off screen.
                c.free_placement = true;
                c.offscreen_placement = true;
                c.global_click_monitor = true;
                c.status_area = self.tray_host;
            }
            Session::Wayland => {
                // Plain toplevels can't choose their position; layer-shell surfaces can.
                c.free_placement = self.shell.has_layer_shell();
                // Hyprland places a layer surface wherever its margins say, past the monitor edge included
                // (checked on Hyprland 0.57). Others clamp or are untested.
                c.offscreen_placement = self.shell == Shell::Hyprland;
                c.global_click_monitor = false;
                // Whatever the desktop, the tray is whoever runs a StatusNotifierWatcher.
                c.status_area = self.tray_host;
            }
            Session::Unknown => {}
        }
        c
    }
}

impl fmt::Display for LinuxDesktop {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match &self.shell {
            Shell::Hyprland if self.is_omarchy => "Omarchy (Hyprland)",
            Shell::Hyprland => "Hyprland",
            Shell::Sway => "Sway",
            Shell::Kde => "KDE Plasma",
            Shell::Gnome => "GNOME",
            Shell::Other(n) => n,
            Shell::Unknown => "unknown desktop",
        };
        let on = match self.session {
            Session::Unknown => "no display",
            Session::X11 => "X11",
            Session::Wayland => "Wayland",
        };
        write!(f, "{name} on {on}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn detect(env: &[(&str, &str)], omarchy_path: Option<&str>, tray_host: bool) -> LinuxDesktop {
        let mut map: HashMap<String, String> = env.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
        map.entry("HOME".into()).or_insert("/home/me".into());
        LinuxDesktop::detect(&map, tray_host, &|p| Some(p) == omarchy_path)
    }

    const HYPRLAND: [(&str, &str); 3] =
        [("XDG_SESSION_TYPE", "wayland"), ("XDG_CURRENT_DESKTOP", "Hyprland"), ("HYPRLAND_INSTANCE_SIGNATURE", "x")];

    fn hyprland_with(extra: &[(&'static str, &'static str)]) -> Vec<(&'static str, &'static str)> {
        HYPRLAND.iter().chain(extra.iter()).copied().collect()
    }

    #[test]
    fn omarchy4() {
        // Omarchy 4 is a system package with OMARCHY_PATH set and its own Quickshell bar as the tray host.
        let d = detect(&hyprland_with(&[("OMARCHY_PATH", "/usr/share/omarchy")]), None, true);
        assert!(d.shell == Shell::Hyprland && d.is_omarchy && d.session == Session::Wayland);
        let a = d.allowed();
        assert!(a.free_placement); // layer-shell
        assert!(a.status_area); // the bar's tray
        assert!(a.offscreen_placement); // Hyprland leaves layer surfaces past the monitor edge
        assert!(!a.global_click_monitor);
        assert_eq!(d.to_string(), "Omarchy (Hyprland) on Wayland");
    }

    #[test]
    fn omarchy_from_its_install_paths() {
        assert!(detect(&HYPRLAND, Some("/usr/share/omarchy"), false).is_omarchy);
        assert!(detect(&HYPRLAND, Some("/home/me/.local/share/omarchy"), false).is_omarchy);
        assert!(!detect(&HYPRLAND, None, false).is_omarchy);
    }

    #[test]
    fn tray_needs_a_host() {
        // No StatusNotifierWatcher (a bar without a tray module): nowhere to live but the desktop.
        assert!(!detect(&HYPRLAND, None, false).allowed().status_area);
        assert!(detect(&HYPRLAND, None, true).allowed().status_area);
    }

    #[test]
    fn gnome_wayland() {
        let d = detect(&[("XDG_SESSION_TYPE", "wayland"), ("XDG_CURRENT_DESKTOP", "ubuntu:GNOME")], None, false);
        assert_eq!(d.shell, Shell::Gnome);
        let a = d.allowed();
        assert!(!a.free_placement && !a.status_area && !a.offscreen_placement);
        assert!(a.media_control && a.system_audio);
    }

    #[test]
    fn sway_keeps_layers_on_screen() {
        let d = detect(&[("XDG_SESSION_TYPE", "wayland"), ("XDG_CURRENT_DESKTOP", "sway"), ("SWAYSOCK", "/tmp/s")], None, false);
        let a = d.allowed();
        assert!(a.free_placement && !a.offscreen_placement);
    }

    #[test]
    fn kde_x11() {
        let d = detect(&[("XDG_SESSION_TYPE", "x11"), ("DISPLAY", ":0"), ("XDG_CURRENT_DESKTOP", "KDE")], None, true);
        assert!(d.session == Session::X11 && d.shell == Shell::Kde);
        assert_eq!(d.allowed(), PlatformCapabilities::ALL);
    }

    #[test]
    fn no_display() {
        let d = detect(&[], None, false);
        assert!(d.session == Session::Unknown && d.shell == Shell::Unknown);
        let a = d.allowed();
        assert!(!a.free_placement && !a.click_through);
    }
}
