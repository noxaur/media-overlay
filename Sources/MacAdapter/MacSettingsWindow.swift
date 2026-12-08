#if os(macOS)
import AppKit

/// A small settings window with the title bar folded into the content, so the page runs edge to edge.
/// Sizes itself to what it holds.
final class MacSettingsWindow {
    private let window: NSWindow

    init(content: NSViewController) {
        window = NSWindow(contentViewController: content)
        window.styleMask = [.titled, .closable, .fullSizeContentView]
        window.titlebarAppearsTransparent = true
        window.titleVisibility = .hidden
        window.title = "Settings"
        window.isMovableByWindowBackground = true
        window.isReleasedWhenClosed = false
        window.collectionBehavior = [.moveToActiveSpace, .fullScreenAuxiliary]
        window.center()
    }

    func show() {
        NSApp.activate(ignoringOtherApps: true)
        window.makeKeyAndOrderFront(nil)
    }
}
#endif
