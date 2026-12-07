import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
#if canImport(CGtk)
import CGtk
import CLinuxShim
#endif
import PlatformInterface

/// Linux: MPRIS for media, the PipeWire/PulseAudio monitor for sound, and (once `GtkRuntime` has started)
/// a wlr-layer-shell overlay and a StatusNotifierItem tray icon. Hyprland's IPC fills in what Wayland
/// keeps from clients: where the monitors and bars are, and where the pointer is.
public final class LinuxPlatform: Platform {
    /// The layer-shell namespace, for Hyprland layer rules (`layerrule = …, match:namespace media-overlay`).
    public static let layerNamespace = "media-overlay"

    public let desktop: LinuxDesktop
    public let preferences: PreferenceStore
    public let hyprland: HyprlandIPC?
    public var statusAreaName: String { "tray" }
    private var timer: DispatchSourceTimer?

    /// Draws the tray icon at the given pixel size. Set by the app, which owns the presentation layer.
    public var renderTrayIcon: ((_ cr: OpaquePointer, _ size: Double) -> Void)?
    /// Tooltip title and body for the tray icon.
    public var trayTooltip: (() -> (String, String))?
    /// Radius around the window centre that stays clickable when the pointer can't be tracked.
    public var discHitRadius: Double = 100

    public init(desktop: LinuxDesktop? = nil, preferences: PreferenceStore = FilePreferences()) {
        self.desktop = desktop ?? LinuxDesktop.detect(trayHost: LinuxPlatform.trayHostPresent())
        self.preferences = preferences
        hyprland = HyprlandIPC()
    }

    // MARK: capabilities

    /// What this build can do here right now.
    public var implemented: PlatformCapabilities {
        var c = PlatformCapabilities.none
        c.mediaControl = which("playerctl") != nil
        c.systemAudio = MonitorAudio.candidates.contains { which($0.0) != nil }
        #if canImport(CGtk)
        if GtkRuntime.started && gtk_layer_is_supported() != 0 {
            c.freePlacement = true
            c.clickThrough = true
            // Hyprland leaves a layer surface wherever its margins put it, past the monitor edge included.
            c.offscreenPlacement = hyprland != nil
            c.statusArea = desktop.trayHost
        }
        #endif
        return c
    }

    public var capabilities: PlatformCapabilities {
        let a = desktop.allowed, i = implemented
        return PlatformCapabilities(mediaControl: a.mediaControl && i.mediaControl, systemAudio: a.systemAudio && i.systemAudio,
                                    freePlacement: a.freePlacement && i.freePlacement,
                                    offscreenPlacement: a.offscreenPlacement && i.offscreenPlacement,
                                    statusArea: a.statusArea && i.statusArea,
                                    globalClickMonitor: a.globalClickMonitor && i.globalClickMonitor,
                                    clickThrough: a.clickThrough && i.clickThrough)
    }

    // MARK: displays

    private var cachedSpace: ScreenSpace?
    private var spaceStamp: Double = -10

    /// The monitor layout, refreshed at most twice a second (monitors come and go, bars resize).
    public var screenSpace: ScreenSpace {
        let now = Self.uptime()
        if let s = cachedSpace, now - spaceStamp < 0.5 { return s }
        let s = ScreenSpace(monitors: hyprland?.monitors() ?? gdkMonitors())
        if !s.monitors.isEmpty || cachedSpace == nil { cachedSpace = s }
        spaceStamp = now
        return cachedSpace ?? s
    }

    public var displays: [Display] {
        screenSpace.screens.map { Display(frame: $0.frame, visibleFrame: $0.visible, menuBarBottom: $0.barBottom) }
    }

    /// The focused monitor, where the record starts.
    public var mainDisplay: Display? {
        let screens = screenSpace.screens
        guard let s = screens.first(where: { $0.monitor.focused }) ?? screens.first else { return nil }
        return Display(frame: s.frame, visibleFrame: s.visible, menuBarBottom: s.barBottom)
    }

    // MARK: pointer

    private var cursorCache: (time: Double, point: CGPoint)?
    private var lastSeenPointer: CGPoint?

    /// Hyprland tells us where the pointer is anywhere on screen; other compositors only while it is over us.
    public var tracksPointerGlobally: Bool { hyprland != nil }

    public var mouseLocation: CGPoint {
        let now = Self.uptime()
        if let c = cursorCache, now - c.time < 0.004 { return c.point }
        if let p = hyprland?.cursorPosition() {
            let core = screenSpace.toCore(p)
            cursorCache = (now, core)
            return core
        }
        return lastSeenPointer ?? CGPoint(x: -10_000, y: -10_000)
    }

    /// Where a pointer event on the overlay happened, in core coordinates.
    func pointerForEvent(local: CGPoint, surfaceTopLeftCore: CGPoint) -> CGPoint {
        // The compositor's own position is exact even while the window is moving under the pointer.
        if let p = hyprland?.cursorPosition() {
            let core = screenSpace.toCore(p)
            cursorCache = (Self.uptime(), core)
            return core
        }
        let p = CGPoint(x: surfaceTopLeftCore.x + local.x, y: surfaceTopLeftCore.y - local.y)
        lastSeenPointer = p
        return p
    }

    func pointerSeen(local: CGPoint, surfaceTopLeftCore: CGPoint) {
        if hyprland == nil { lastSeenPointer = CGPoint(x: surfaceTopLeftCore.x + local.x, y: surfaceTopLeftCore.y - local.y) }
    }

    // MARK: theme

    private var darkCache: (time: Double, dark: Bool)?

    /// GNOME's colour-scheme key, which Omarchy's themes set; falls back to the GTK theme's name.
    public var prefersDark: Bool {
        let now = Self.uptime()
        if let d = darkCache, now - d.time < 2 { return d.dark }
        var dark = true
        #if canImport(CGtk)
        if GtkRuntime.started, let source = g_settings_schema_source_get_default(),
           let schema = g_settings_schema_source_lookup(source, "org.gnome.desktop.interface", 1) {
            g_settings_schema_unref(schema)
            if let settings = g_settings_new("org.gnome.desktop.interface") {
                if let scheme = g_settings_get_string(settings, "color-scheme") {
                    let s = String(cString: scheme)
                    g_free(scheme)
                    if s == "prefer-dark" { dark = true } else if s == "prefer-light" { dark = false } else if let theme = g_settings_get_string(settings, "gtk-theme") {
                        dark = String(cString: theme).lowercased().contains("dark")
                        g_free(theme)
                    }
                }
                g_object_unref(UnsafeMutableRawPointer(settings))
            }
        }
        #endif
        darkCache = (now, dark)
        return dark
    }

    // MARK: Platform

    public func makeMedia() -> MediaController { MPRISMedia() }
    public func makeAudio() -> AudioSource { MonitorAudio() }

    private weak var tray: AnyObject?

    public func makeStatusItem() -> StatusAreaItem? {
        #if canImport(CGtk)
        guard GtkRuntime.started, desktop.trayHost, let item = TrayItem(platform: self) else { return nil }
        tray = item
        return item
        #else
        return nil
        #endif
    }

    /// Wayland doesn't let one client watch clicks in another, so an open tray record closes with Esc or the icon.
    public func monitorClicksElsewhere(_ handler: @escaping () -> Void) -> AnyObject? { nil }

    /// 60 Hz on the main queue. Under GTK the main queue is drained by GLib's loop, so this keeps running
    /// while the overlay is hidden in the tray.
    public func startFrameClock(_ tick: @escaping (Double) -> Void) {
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.schedule(deadline: .now(), repeating: .nanoseconds(16_666_667), leeway: .milliseconds(1))
        let start = DispatchTime.now().uptimeNanoseconds
        t.setEventHandler { [weak self] in
            let now = Double(DispatchTime.now().uptimeNanoseconds - start) / 1e9
            tick(now)
            #if canImport(CGtk)
            (self?.tray as? TrayItem)?.frame(at: now)
            #endif
        }
        t.resume()
        timer = t
    }

    public func quit() {
        #if canImport(CGtk)
        if GtkRuntime.started { GtkRuntime.quit(); return }
        #endif
        exit(0)
    }

    // MARK: Hyprland niceties

    /// Layer rules so the overlay moves without Hyprland's open/close animation lagging behind it,
    /// and isn't blurred or dimmed like a bar. Runtime only: nothing is written to the user's config.
    public func applyHyprlandRules() -> [String] {
        guard let h = hyprland else { return [] }
        let ns = Self.layerNamespace
        // Lua-configured Hyprland (0.55+, Omarchy 4) takes rules through `eval`; older ones through `keyword`,
        // with the 0.53 match: syntax first, then the classic one.
        let attempts: [(String, () -> String)] = [
            ("eval", { h.eval("hl.layer_rule({ match = { namespace = \"^(\(ns))$\" }, no_anim = true, animation = \"none\" })") }),
            ("keyword", { h.keyword("layerrule", "match:namespace ^(\(ns))$, no_anim on") }),
            ("keyword", { h.keyword("layerrule", "noanim, ^(\(ns))$") }),
        ]
        var replies: [String] = []
        for (kind, run) in attempts {
            let r = run().trimmingCharacters(in: .whitespacesAndNewlines)
            replies.append("\(kind) → \(r)")
            if r == "ok" { break }
        }
        return replies
    }

    // MARK: helpers

    static func uptime() -> Double { Double(DispatchTime.now().uptimeNanoseconds) / 1e9 }

    /// A StatusNotifierWatcher on the session bus means a tray will show our icon (Waybar, the Omarchy shell, KDE…).
    public static func trayHostPresent() -> Bool {
        #if canImport(CGtk)
        return mo_tray_host_present() != 0
        #else
        return false
        #endif
    }

    #if canImport(CGtk)
    func gdkMonitor(named name: String) -> OpaquePointer? {
        guard let display = gdk_display_get_default(), let list = gdk_display_get_monitors(display) else { return nil }
        for i in 0..<g_list_model_get_n_items(list) {
            guard let item = g_list_model_get_item(list, i) else { continue }
            let mon = OpaquePointer(item)
            g_object_unref(item)
            if let c = gdk_monitor_get_connector(mon), String(cString: c) == name { return mon }
        }
        return nil
    }

    /// Monitors from GDK, for compositors without Hyprland's IPC. GDK knows no reserved areas.
    private func gdkMonitors() -> [HyprMonitor] {
        guard GtkRuntime.started, let display = gdk_display_get_default(), let list = gdk_display_get_monitors(display) else { return [] }
        var out: [HyprMonitor] = []
        for i in 0..<g_list_model_get_n_items(list) {
            guard let item = g_list_model_get_item(list, i) else { continue }
            let mon = OpaquePointer(item)
            var r = GdkRectangle()
            gdk_monitor_get_geometry(mon, &r)
            let name = gdk_monitor_get_connector(mon).map { String(cString: $0) } ?? "monitor-\(i)"
            out.append(HyprMonitor(name: name, x: Double(r.x), y: Double(r.y), width: Double(r.width), height: Double(r.height),
                                   focused: i == 0))
            g_object_unref(item)
        }
        return out
    }
    #else
    func gdkMonitor(named name: String) -> OpaquePointer? { nil }
    private func gdkMonitors() -> [HyprMonitor] { [] }
    #endif
}

/// Preferences in `$XDG_CONFIG_HOME/media-overlay/preferences.json`.
public final class FilePreferences: PreferenceStore {
    private let url: URL
    private var values: [String: Bool]

    public init(env: [String: String] = ProcessInfo.processInfo.environment) {
        let base = env["XDG_CONFIG_HOME"].map { URL(fileURLWithPath: $0) }
            ?? URL(fileURLWithPath: env["HOME"] ?? NSTemporaryDirectory()).appendingPathComponent(".config")
        url = base.appendingPathComponent("media-overlay/preferences.json")
        values = (try? Data(contentsOf: url)).flatMap { try? JSONDecoder().decode([String: Bool].self, from: $0) } ?? [:]
    }

    public func bool(_ key: String) -> Bool { values[key] ?? false }

    public func set(_ value: Bool, for key: String) {
        guard values[key] != value else { return }
        values[key] = value
        try? FileManager.default.createDirectory(at: url.deletingLastPathComponent(), withIntermediateDirectories: true)
        try? JSONEncoder().encode(values).write(to: url, options: .atomic)
    }
}
