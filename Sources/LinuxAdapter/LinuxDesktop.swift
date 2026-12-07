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
    /// Omarchy: Hyprland with Waybar, which has a tray.
    public var isOmarchy: Bool

    public init(session: Session, shell: Shell, isOmarchy: Bool) {
        self.session = session
        self.shell = shell
        self.isOmarchy = isOmarchy
    }

    public static func detect(env: [String: String] = ProcessInfo.processInfo.environment,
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
        let omarchy = env["OMARCHY_PATH"] != nil || (!home.isEmpty && fileExists(home + "/.local/share/omarchy"))
        return LinuxDesktop(session: session, shell: shell, isOmarchy: omarchy && shell == .hyprland)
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
            c.statusArea = shell != .gnome   // GNOME has no tray without an extension
        case .wayland:
            // Plain toplevels can't choose their position; layer-shell surfaces can, but stay on the output.
            c.freePlacement = shell.hasLayerShell
            c.offscreenPlacement = false
            c.globalClickMonitor = false
            c.statusArea = shell == .kde || shell == .sway || shell == .hyprland && isOmarchy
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
