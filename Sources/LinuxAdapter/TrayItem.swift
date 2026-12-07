#if canImport(CGtk)
import CGtk
import CLinuxShim
import Foundation
import PlatformInterface

/// The record's home in the tray: a StatusNotifierItem whose icon is the spinning record, drawn by the app.
/// Left click drops the record out of the bar, right click shows the core's menu (dbusmenu), scrolling winds it.
final class TrayItem: StatusAreaItem {
    private unowned let platform: LinuxPlatform
    private var tray: OpaquePointer?
    private var menuActions: [Int: () -> Void] = [:]
    private var lastIcon: Double = -1
    private var iconSize = 64
    private var surface: OpaquePointer?

    var onClick: (() -> Void)?
    var onContextMenu: (() -> [MenuEntry])?
    var isHighlighted = false
    /// Where the icon was last clicked. Wayland can't tell us where the bar put it, so before the first
    /// click this is a guess: the top-right of the focused monitor, where Omarchy and Waybar keep the tray.
    private var clickedAt: CGPoint?

    init?(platform: LinuxPlatform) {
        self.platform = platform
        let callbacks = MoTrayCallbacks(
            activate: { ctx, x, y in TrayItem.from(ctx).activated(x: x, y: y) },
            secondary_activate: { ctx, _, _ in TrayItem.from(ctx).onClick?() },
            scroll: { _, _, _ in },
            menu_about_to_show: { ctx in TrayItem.from(ctx).refreshMenu() },
            // Later, not inside the D-Bus dispatch: an action may take the record out of the tray and free it.
            menu_clicked: { ctx, id in
                guard let run = TrayItem.from(ctx).menuActions[Int(id)] else { return }
                DispatchQueue.main.async(execute: run)
            },
            host_changed: { ctx, present in if present != 0 { TrayItem.from(ctx).lastIcon = -1 } })
        // The C side only holds a weak, unretained pointer; deinit frees it before self goes away.
        let ctx = Unmanaged.passUnretained(self).toOpaque()
        guard let t = mo_tray_new("media-overlay", "Media Overlay", callbacks, ctx) else { return nil }
        tray = t
        surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, Int32(iconSize), Int32(iconSize))
        refreshMenu()
        frame(at: 0)
    }

    deinit {
        mo_tray_free(tray)
        if let surface { cairo_surface_destroy(surface) }
    }

    private static func from(_ ctx: UnsafeMutableRawPointer?) -> TrayItem {
        Unmanaged<TrayItem>.fromOpaque(ctx!).takeUnretainedValue()
    }

    var anchor: CGPoint? {
        if let clickedAt { return clickedAt }
        guard let d = platform.mainDisplay else { return nil }
        guard let bar = d.menuBarBottom else {
            // No bar geometry either: the top-right corner of the usable area.
            return CGPoint(x: d.visibleFrame.maxX - 140, y: d.visibleFrame.maxY - 1)
        }
        return CGPoint(x: d.frame.maxX - 140, y: bar + (d.frame.maxY - bar) / 2)
    }

    private func activated(x: Int32, y: Int32) {
        // The host's coordinates are usually 0, 0 (Quickshell, Waybar); the pointer is on the icon right now.
        if x != 0 || y != 0 {
            clickedAt = platform.screenSpace.toCore(CGPoint(x: Double(x), y: Double(y)))
        } else if platform.tracksPointerGlobally {
            var p = platform.mouseLocation
            // Centre it on the bar, whatever height the click landed at.
            if let d = platform.display(at: p), let bar = d.menuBarBottom { p.y = bar + (d.frame.maxY - bar) / 2 }
            clickedAt = p
        }
        onClick?()
    }

    // MARK: menu

    private func refreshMenu() {
        let entries = onContextMenu?() ?? []
        menuActions = [:]
        var rows: [(id: Int32, label: String, enabled: Bool, toggle: Int32)] = []
        for (i, e) in entries.enumerated() {
            let id = Int32(i + 1)
            switch e.kind {
            case .separator: rows.append((0, "", false, -1))
            case .label: rows.append((id, e.title, false, -1))
            case .action(let run):
                menuActions[Int(id)] = run
                rows.append((id, e.title, true, e.checked ? 1 : -1))
            }
        }
        // Keep the C strings alive across the call.
        let labels = rows.map { strdup($0.label) }
        defer { labels.forEach { free($0) } }
        var items = rows.enumerated().map { i, r in
            MoMenuItem(id: r.id, label: labels[i], enabled: r.enabled ? 1 : 0, toggle: r.toggle)
        }
        mo_tray_set_menu(tray, &items, Int32(items.count))
    }

    // MARK: icon

    /// Called every frame by the platform; redraws the icon a few times a second.
    func frame(at t: Double) {
        guard t - lastIcon >= 0.2 || lastIcon < 0 else { return }
        lastIcon = t
        if let tip = platform.trayTooltip?() { mo_tray_set_tooltip(tray, tip.0, tip.1) }
        guard let surface, let render = platform.renderTrayIcon, let cr = cairo_create(surface) else { return }
        cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR)
        cairo_paint(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_OVER)
        render(cr, Double(iconSize))
        cairo_destroy(cr)
        cairo_surface_flush(surface)
        mo_tray_set_icon(tray, Int32(iconSize), Int32(iconSize), cairo_image_surface_get_stride(surface),
                         cairo_image_surface_get_data(surface))
    }
}
#endif
