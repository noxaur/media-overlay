import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// What the system lets the app do. The core reads this to decide which ways of docking exist,
/// instead of asking which operating system it is on.
public struct PlatformCapabilities: Equatable, CustomStringConvertible {
    /// Read the now-playing track and control the player.
    public var mediaControl: Bool
    /// Listen to everything the system plays.
    public var systemAudio: Bool
    /// Put a window at any global position (macOS, X11, wlr-layer-shell). Plain Wayland toplevels can't.
    public var freePlacement: Bool
    /// Let a window hang past the screen edge, needed to tuck the record into an edge.
    public var offscreenPlacement: Bool
    /// A menu bar or tray to live in.
    public var statusArea: Bool
    /// See clicks in other apps, so an open menu-bar record can close like a menu.
    public var globalClickMonitor: Bool
    /// Whether windows can let clicks through their transparent parts.
    public var clickThrough: Bool

    public init(mediaControl: Bool, systemAudio: Bool, freePlacement: Bool, offscreenPlacement: Bool,
                statusArea: Bool, globalClickMonitor: Bool, clickThrough: Bool) {
        self.mediaControl = mediaControl
        self.systemAudio = systemAudio
        self.freePlacement = freePlacement
        self.offscreenPlacement = offscreenPlacement
        self.statusArea = statusArea
        self.globalClickMonitor = globalClickMonitor
        self.clickThrough = clickThrough
    }

    public static let all = PlatformCapabilities(mediaControl: true, systemAudio: true, freePlacement: true,
                                                 offscreenPlacement: true, statusArea: true,
                                                 globalClickMonitor: true, clickThrough: true)
    public static let none = PlatformCapabilities(mediaControl: false, systemAudio: false, freePlacement: false,
                                                  offscreenPlacement: false, statusArea: false,
                                                  globalClickMonitor: false, clickThrough: false)

    public var description: String {
        let rows: [(String, Bool)] = [
            ("media control", mediaControl), ("system audio", systemAudio), ("free placement", freePlacement),
            ("off-screen placement", offscreenPlacement), ("status area", statusArea),
            ("global click monitor", globalClickMonitor), ("click-through", clickThrough),
        ]
        return rows.map { "\($0.1 ? "yes" : "no ")  \($0.0)" }.joined(separator: "\n")
    }
}

public protocol PreferenceStore: AnyObject {
    /// The stored value, or nil when nothing was ever set.
    func value(_ key: String) -> Bool?
    /// Stores `value`; nil forgets the key.
    func set(_ value: Bool?, for key: String)
}

extension PreferenceStore {
    public func bool(_ key: String) -> Bool { value(key) ?? false }
}

/// Preferences kept in memory only.
public final class MemoryPreferences: PreferenceStore {
    private var values: [String: Bool] = [:]
    public init() {}
    public func value(_ key: String) -> Bool? { values[key] }
    public func set(_ value: Bool?, for key: String) { values[key] = value }
}

/// The operating system this build runs on. Only feature flags ask; everything else reads `PlatformCapabilities`.
public enum PlatformKind: String, CaseIterable, Hashable {
    case macOS, linux

    public var name: String {
        switch self {
        case .macOS: "macOS"
        case .linux: "Linux"
        }
    }

    #if os(macOS)
    public static let current = PlatformKind.macOS
    #else
    public static let current = PlatformKind.linux
    #endif
}

/// Everything the shared core needs from the operating system. One implementation per platform.
public protocol Platform: AnyObject {
    var capabilities: PlatformCapabilities { get }
    var displays: [Display] { get }
    /// Where the record starts. Defaults to the first display.
    var mainDisplay: Display? { get }
    var mouseLocation: CGPoint { get }
    var preferences: PreferenceStore { get }
    /// What people call the status area here, for menus: "menu bar" on macOS, "tray" on Linux.
    var statusAreaName: String { get }

    func makeMedia() -> MediaController
    func makeAudio() -> AudioSource
    /// The system output volume, or nil when the platform can't set it.
    func makeVolume() -> OutputVolume?
    /// A new menu bar / tray item, or nil when there is no status area.
    func makeStatusItem() -> StatusAreaItem?
    /// The dropdown the record opens into from the status area, or nil to let it hang there bare.
    func makeStatusPanel() -> StatusPanel?
    /// Whether `openSettings()` shows a settings window. Without one, flags are toggled from the menu.
    var hasSettings: Bool { get }
    func openSettings()
    /// Calls `handler` for clicks in other apps until the returned token is released.
    func monitorClicksElsewhere(_ handler: @escaping () -> Void) -> AnyObject?
    /// Calls `tick` with a timestamp in seconds once per display frame, forever.
    func startFrameClock(_ tick: @escaping (Double) -> Void)
    func quit()
}

extension Platform {
    public var mainDisplay: Display? { displays.first }
    public var statusAreaName: String { "menu bar" }
    public func makeStatusPanel() -> StatusPanel? { nil }
    public func makeVolume() -> OutputVolume? { nil }
    public var hasSettings: Bool { false }
    public func openSettings() {}

    /// The display holding `p`, or the nearest one.
    public func display(at p: CGPoint) -> Display? {
        displays.first { $0.frame.contains(p) } ?? displays.min { distance($0.frame, p) < distance($1.frame, p) }
    }
}

func distance(_ f: CGRect, _ p: CGPoint) -> CGFloat {
    hypot(max(f.minX - p.x, 0, p.x - f.maxX), max(f.minY - p.y, 0, p.y - f.maxY))
}
