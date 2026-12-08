#if os(macOS)
import AppKit
import PlatformInterface

/// Lets every click through to the status button underneath.
private final class PassthroughView: NSView {
    override func hitTest(_ point: NSPoint) -> NSView? { nil }
}

/// The menu bar half of the app: a status item showing `icon`, which drops the record down when clicked.
final class MacStatusItem: StatusAreaItem {
    private let item: NSStatusItem
    private let receiver = ClickReceiver()
    var onClick: (() -> Void)?
    var onContextMenu: (() -> [MenuEntry])?

    init(width: CGFloat, icon: NSView) {
        item = NSStatusBar.system.statusItem(withLength: width)
        receiver.owner = self
        guard let button = item.button else { return }
        // A button with no title or image is sized to zero height, so clicks miss it; a clear image gives it a body.
        button.image = NSImage(size: NSSize(width: width, height: NSStatusBar.system.thickness), flipped: false) { _ in true }
        let wrap = PassthroughView(frame: button.bounds)
        wrap.autoresizingMask = [.width, .height]
        icon.frame = wrap.bounds
        icon.autoresizingMask = [.width, .height]
        wrap.addSubview(icon)
        button.addSubview(wrap)
        button.setAccessibilityLabel("Media Overlay")
        button.target = receiver
        button.action = #selector(ClickReceiver.clicked)
        // On press, like every other menu bar item.
        button.sendAction(on: [.leftMouseDown, .rightMouseDown])
    }

    deinit { NSStatusBar.system.removeStatusItem(item) }

    var anchor: CGPoint? {
        guard let w = item.button?.window else { return nil }
        return CGPoint(x: w.frame.midX, y: w.frame.midY)
    }

    var isHighlighted: Bool {
        get { item.button?.isHighlighted ?? false }
        set {
            item.button?.highlight(newValue)
            // The button's own press tracking resets the highlight when the mouse comes up; set it again after.
            DispatchQueue.main.async { [weak self] in self?.item.button?.highlight(newValue) }
        }
    }

    fileprivate func clicked() {
        let e = NSApp.currentEvent
        if e?.type == .rightMouseDown || e?.modifierFlags.contains(.control) == true, let entries = onContextMenu?() {
            item.menu = NativeMenu.make(entries)
            item.button?.performClick(nil)
            item.menu = nil
        } else {
            onClick?()
        }
    }

    private final class ClickReceiver: NSObject {
        weak var owner: MacStatusItem?
        @objc func clicked() { owner?.clicked() }
    }
}
#endif
