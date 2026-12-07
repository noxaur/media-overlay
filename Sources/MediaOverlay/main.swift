import AppKit

if let i = CommandLine.arguments.firstIndex(of: "--render-icon"), i + 1 < CommandLine.arguments.count {
    MainActor.assumeIsolated { IconRenderer.render(to: CommandLine.arguments[i + 1]) }
    exit(0)
}

final class AppDelegate: NSObject, NSApplicationDelegate {
    var overlay: OverlayController?

    func applicationDidFinishLaunching(_ notification: Notification) {
        overlay = OverlayController()
    }
}

let app = NSApplication.shared
let delegate = AppDelegate()
app.delegate = delegate
app.setActivationPolicy(.accessory)
app.run()
