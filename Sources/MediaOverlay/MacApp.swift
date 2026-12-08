#if os(macOS)
import AppKit
import MacAdapter
import OverlayCore
import OverlayUI
import SwiftUI

enum MacApp {
    static func main() {
        if let i = CommandLine.arguments.firstIndex(of: "--render-icon"), i + 1 < CommandLine.arguments.count {
            MainActor.assumeIsolated { IconRenderer.render(to: CommandLine.arguments[i + 1]) }
            exit(0)
        }
        if CommandLine.arguments.contains("--print-volume") {
            // Reads the system output volume the deck's knob turns (read-only).
            print(MacPlatform().makeVolume()?.level.map { String(format: "%.3f", $0) } ?? "no volume control on this output")
            exit(0)
        }
        if let i = CommandLine.arguments.firstIndex(of: "--render-vinyl-motion"), i + 1 < CommandLine.arguments.count {
            MainActor.assumeIsolated { VinylMotionStrip.render(to: CommandLine.arguments[i + 1]) }
            exit(0)
        }
        if let i = CommandLine.arguments.firstIndex(of: "--render-vinyl"), i + 1 < CommandLine.arguments.count {
            let rest = Array(CommandLine.arguments[(i + 2)...])
            MainActor.assumeIsolated { VinylSnapshot.render(to: CommandLine.arguments[i + 1], args: rest) }
            exit(0)
        }
        let app = NSApplication.shared
        let delegate = AppDelegate()
        app.delegate = delegate
        app.setActivationPolicy(.accessory)
        app.run()
    }
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    var controller: OverlayController?

    func applicationDidFinishLaunching(_ notification: Notification) {
        let platform = MacPlatform()
        let model = Model(media: platform.makeMedia(), audio: platform.makeAudio())
        model.flags = FeatureFlags(store: platform.preferences)
        model.onTick = { [unowned model] in model.objectWillChange.send() }

        platform.statusItemWidth = Metrics.menubarItemWidth
        platform.makeStatusIcon = { NSHostingView(rootView: MenubarIcon(m: model)) }
        platform.statusPanelSize = CGSize(width: Metrics.panelWidth, height: Metrics.panelHeight)
        platform.makeStatusPanelContent = { [weak self] in
            NSHostingView(rootView: MenubarPanel(m: model, menu: { self?.controller?.contextMenu() ?? [] }))
        }
        platform.prefersGlass = { model.flags.isOn(.liquidGlass) }
        let flags = FlagsObserver(model.flags)
        platform.makeSettingsContent = {
            let host = NSHostingController(rootView: SettingsView(flags: flags))
            host.sizingOptions = .preferredContentSize
            return host
        }
        let surface = MacSurface(size: CGSize(width: Metrics.windowWidth, height: Metrics.windowHeight),
                                 content: NSHostingView(rootView: DiscScene(m: model)))
        controller = OverlayController(model: model, platform: platform, surface: surface)
        // For screenshots: MO_OPEN_SETTINGS=1, or =light / =dark to force the look.
        if let look = ProcessInfo.processInfo.environment["MO_OPEN_SETTINGS"] {
            if look == "light" { NSApp.appearance = NSAppearance(named: .aqua) }
            if look == "dark" { NSApp.appearance = NSAppearance(named: .darkAqua) }
            platform.openSettings()
        }
    }
}
#endif
