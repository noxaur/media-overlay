#if os(macOS)
import AppKit
import PlatformInterface
import QuartzCore

/// macOS: Now Playing through MediaRemote, a Core Audio process tap, NSPanel windows and an NSStatusItem.
public final class MacPlatform: Platform {
    /// Builds the view that draws the record inside the menu bar item. Set by the app, which owns the presentation layer.
    public var makeStatusIcon: (() -> NSView)?
    public var statusItemWidth: CGFloat = 28
    /// Builds what fills the menu bar dropdown, and its size. Nil leaves the record hanging under the bar on its own.
    public var makeStatusPanelContent: (() -> NSView)?
    public var statusPanelSize = CGSize(width: 292, height: 396)
    /// Whether the dropdown is Liquid Glass (macOS 26+) or the older frosted popover.
    public var prefersGlass: () -> Bool = { true }
    /// Builds what fills the settings window. Nil means there is no settings window.
    public var makeSettingsContent: (() -> NSViewController)?
    private var settingsWindow: MacSettingsWindow?

    public let preferences: PreferenceStore = UserDefaultsPreferences()
    private var frameClock: FrameClock?

    public init() {}

    public var capabilities: PlatformCapabilities { .all }

    public var displays: [Display] {
        NSScreen.screens.map { s in
            // An auto-hiding menu bar leaves the visible frame full height; use the bar's thickness then.
            let bottom = s.visibleFrame.maxY < s.frame.maxY - 1 ? s.visibleFrame.maxY : s.frame.maxY - NSStatusBar.system.thickness
            return Display(frame: s.frame, visibleFrame: s.visibleFrame, menuBarBottom: bottom)
        }
    }

    /// NSScreen.main is the screen with the key window; for an accessory app that's the one with the menu bar in use.
    public var mainDisplay: Display? {
        let main = NSScreen.main ?? NSScreen.screens.first
        return displays.first { $0.frame == main?.frame }
    }

    public var mouseLocation: CGPoint { NSEvent.mouseLocation }

    public func makeMedia() -> MediaController { MediaRemoteMedia() }
    public func makeAudio() -> AudioSource { ProcessTapAudio() }
    public func makeVolume() -> OutputVolume? { SystemVolume() }

    public func makeStatusItem() -> StatusAreaItem? {
        guard let icon = makeStatusIcon?() else { return nil }
        return MacStatusItem(width: statusItemWidth, icon: icon)
    }

    public func makeStatusPanel() -> StatusPanel? {
        guard let content = makeStatusPanelContent?() else { return nil }
        return MacStatusPanel(size: statusPanelSize, content: content, glass: prefersGlass())
    }

    public var hasSettings: Bool { makeSettingsContent != nil }

    public func openSettings() {
        if settingsWindow == nil, let content = makeSettingsContent?() {
            settingsWindow = MacSettingsWindow(content: content)
        }
        settingsWindow?.show()
    }

    public func monitorClicksElsewhere(_ handler: @escaping () -> Void) -> AnyObject? {
        ClickMonitor(handler)
    }

    public func startFrameClock(_ tick: @escaping (Double) -> Void) {
        frameClock = FrameClock(tick)
    }

    public func quit() { NSApp.terminate(nil) }
}

final class UserDefaultsPreferences: PreferenceStore {
    func value(_ key: String) -> Bool? { UserDefaults.standard.object(forKey: key) as? Bool }
    func set(_ value: Bool?, for key: String) {
        if let value { UserDefaults.standard.set(value, forKey: key) } else { UserDefaults.standard.removeObject(forKey: key) }
    }
}

/// A global mouse-down monitor that lasts as long as this object.
private final class ClickMonitor {
    private var token: Any?
    init(_ handler: @escaping () -> Void) {
        token = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { _ in handler() }
    }
    deinit { if let token { NSEvent.removeMonitor(token) } }
}

/// A display link tied to the screen rather than a window, so it keeps running while the panel is hidden.
private final class FrameClock: NSObject {
    private let tick: (Double) -> Void
    private var link: CADisplayLink?

    init(_ tick: @escaping (Double) -> Void) {
        self.tick = tick
        super.init()
        let screen = NSScreen.main ?? NSScreen.screens[0]
        let link = screen.displayLink(target: self, selector: #selector(frame(_:)))
        link.add(to: .main, forMode: .common)
        self.link = link
    }

    @objc private func frame(_ link: CADisplayLink) { tick(link.timestamp) }
}
#endif
