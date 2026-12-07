import Foundation
import PlatformInterface

/// Which Linux desktop this is, and what it lets an overlay do.
/// Pure: reads an environment dictionary and a file-exists check, so it is testable anywhere.
public struct LinuxDesktop: Equatable, CustomStringConvertible {
    public enum Session: String { case wayland, x11, unknown }
    public enum Shell: Equatable {
        case hyprland, sway, kde, gnome, other(String), unknown
        /// Speaks wlr-layer-shell, the Wayland protocol for overlays and bars that sit at a chosen spot.
        var hasLayerShell: Bool {
            switch self {
            case .hyprland, .sway, .kde: return true
            default: return false
            }
        }
    }

    public var session: Session
    public var shell: Shell
    /// Omarchy: Hyprland with Omarchy's own bar (a Quickshell shell since 4.x, Waybar before), both with a tray.
    public var isOmarchy: Bool
    /// A StatusNotifierWatcher is on the session bus, so a tray will show our icon
    /// (Waybar, the Omarchy shell, KDE, GNOME with the AppIndicator extension…).
    public var trayHost: Bool

    public init(session: Session, shell: Shell, isOmarchy: Bool, trayHost: Bool = false) {
        self.session = session
        self.shell = shell
        self.isOmarchy = isOmarchy
        self.trayHost = trayHost
    }

    /// Paths an Omarchy install leaves: the system package (4.x) and the older git checkout in the home folder.
    static let omarchyPaths = ["/usr/share/omarchy", "/.local/share/omarchy"]

    public static func detect(env: [String: String] = ProcessInfo.processInfo.environment,
                              trayHost: Bool = false,
                              fileExists: (String) -> Bool = { FileManager.default.fileExists(atPath: $0) }) -> LinuxDesktop {
        let type = env["XDG_SESSION_TYPE"]?.lowercased()
        let session: Session
        if type == "wayland" || (type == nil && env["WAYLAND_DISPLAY"] != nil) {
            session = .wayland
        } else if type == "x11" || env["DISPLAY"] != nil {
            session = .x11
        } else {
            session = .unknown
        }

        // XDG_CURRENT_DESKTOP is a colon list, e.g. "ubuntu:GNOME" or "KDE".
        let names = (env["XDG_CURRENT_DESKTOP"] ?? env["DESKTOP_SESSION"] ?? "").lowercased().split(separator: ":").map(String.init)
        let shell: Shell
        if env["HYPRLAND_INSTANCE_SIGNATURE"] != nil || names.contains("hyprland") {
            shell = .hyprland
        } else if env["SWAYSOCK"] != nil || names.contains("sway") {
            shell = .sway
        } else if names.contains("kde") || names.contains("plasma") {
            shell = .kde
        } else if names.contains(where: { $0.contains("gnome") }) {
            shell = .gnome
        } else if let first = names.first {
            shell = .other(first)
        } else {
            shell = .unknown
        }

        let home = env["HOME"] ?? ""
        let omarchy = env["OMARCHY_PATH"] != nil
            || fileExists(omarchyPaths[0])
            || (!home.isEmpty && fileExists(home + omarchyPaths[1]))
        return LinuxDesktop(session: session, shell: shell, isOmarchy: omarchy && shell == .hyprland, trayHost: trayHost)
    }

    /// What this desktop permits, whatever this build implements.
    public var allowed: PlatformCapabilities {
        var c = PlatformCapabilities.none
        c.mediaControl = true          // MPRIS is everywhere
        c.systemAudio = true           // PipeWire / PulseAudio monitor source
        c.clickThrough = session != .unknown
        switch session {
        case .x11:
            // X11 lets any client place itself anywhere, snoop clicks and hang off screen.
            c.freePlacement = true
            c.offscreenPlacement = true
            c.globalClickMonitor = true
            c.statusArea = trayHost
        case .wayland:
            // Plain toplevels can't choose their position; layer-shell surfaces can.
            c.freePlacement = shell.hasLayerShell
            // Hyprland places a layer surface wherever its margins say, past the monitor edge included
            // (checked on Hyprland 0.57). Others clamp or are untested.
            c.offscreenPlacement = shell == .hyprland
            c.globalClickMonitor = false
            // Whatever the desktop, the tray is whoever runs a StatusNotifierWatcher.
            c.statusArea = trayHost
        case .unknown:
            break
        }
        return c
    }

    public var description: String {
        let name: String
        switch shell {
        case .hyprland: name = isOmarchy ? "Omarchy (Hyprland)" : "Hyprland"
        case .sway: name = "Sway"
        case .kde: name = "KDE Plasma"
        case .gnome: name = "GNOME"
        case .other(let n): name = n
        case .unknown: name = "unknown desktop"
        }
        return "\(name) on \(session == .unknown ? "no display" : session.rawValue == "x11" ? "X11" : "Wayland")"
    }
}
