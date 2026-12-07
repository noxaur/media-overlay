#if os(macOS)
import AppKit
import PlatformInterface

/// A borderless, transparent, always-on-top panel that may sit partly off screen.
final class OverlayPanel: NSPanel {
    init(size: CGSize) {
        super.init(contentRect: NSRect(origin: .zero, size: size),
                   styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = false
        level = .floating
        isFloatingPanel = true
        hidesOnDeactivate = false
        isMovable = false
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle]
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }
    // Allow the disc to slide past the screen edge when stashed.
    override func constrainFrameRect(_ frameRect: NSRect, to screen: NSScreen?) -> NSRect { frameRect }
}

/// The overlay window on macOS: an `OverlayPanel` showing `content`, with an input layer on top.
public final class MacSurface: OverlaySurface {
    let panel: OverlayPanel
    private let inputView: InputView

    public weak var input: OverlayInputHandler? {
        get { inputView.handler }
        set { inputView.handler = newValue }
    }

    public init(size: CGSize, content: NSView) {
        panel = OverlayPanel(size: size)
        inputView = InputView(frame: NSRect(origin: .zero, size: size))
        content.frame = inputView.bounds
        content.autoresizingMask = [.width, .height]
        let container = NSView(frame: inputView.bounds)
        container.addSubview(content)
        container.addSubview(inputView)
        panel.contentView = container
    }

    public var isVisible: Bool { panel.isVisible }

    public var passesClicksThrough: Bool {
        get { panel.ignoresMouseEvents }
        set { panel.ignoresMouseEvents = newValue }
    }

    public var level: SurfaceLevel {
        get { panel.level == .popUpMenu ? .aboveMenus : .floating }
        set { panel.level = newValue == .aboveMenus ? .popUpMenu : .floating }
    }

    public var prefersDark: Bool {
        panel.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
    }

    public func setOrigin(_ p: CGPoint) { panel.setFrameOrigin(p) }
    public func show() { panel.orderFrontRegardless() }
    public func hide() { panel.orderOut(nil) }

    public func setCursor(_ c: PointerCursor) {
        switch c {
        case .arrow: NSCursor.arrow.set()
        case .grabbing: NSCursor.closedHand.set()
        }
    }
}

/// Transparent view on top of the SwiftUI scene that receives all mouse and keyboard events.
final class InputView: NSView {
    weak var handler: OverlayInputHandler?

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    private func pointer(_ e: NSEvent) -> PointerEvent {
        PointerEvent(location: NSEvent.mouseLocation, timestamp: e.timestamp, altHeld: e.modifierFlags.contains(.option))
    }

    override func mouseDown(with e: NSEvent) {
        window?.makeKey()
        window?.makeFirstResponder(self)
        handler?.pointerDown(pointer(e))
    }
    override func mouseDragged(with e: NSEvent) { handler?.pointerDragged(pointer(e)) }
    override func mouseUp(with e: NSEvent) { handler?.pointerUp(pointer(e)) }

    override func scrollWheel(with e: NSEvent) {
        handler?.scrolled(ScrollEvent(dx: e.scrollingDeltaX, dy: e.scrollingDeltaY, precise: e.hasPreciseScrollingDeltas))
    }

    override func keyDown(with e: NSEvent) {
        let key: KeyPress
        switch e.keyCode {
        case 49: key = .space
        case 53: key = .escape
        case 123: key = .left
        case 124: key = .right
        default: key = .character(e.charactersIgnoringModifiers ?? "")
        }
        if handler?.key(key) != true { super.keyDown(with: e) }
    }

    override func rightMouseDown(with e: NSEvent) {
        guard let entries = handler?.contextMenu() else { return }
        NSMenu.popUpContextMenu(NativeMenu.make(entries), with: e, for: self)
    }
}

/// Draws the core's `MenuEntry` rows as an NSMenu.
enum NativeMenu {
    private final class Action: NSObject {
        let run: () -> Void
        init(_ run: @escaping () -> Void) { self.run = run }
        @objc func fire() { run() }
    }

    static func make(_ entries: [MenuEntry]) -> NSMenu {
        let menu = NSMenu()
        for e in entries {
            switch e.kind {
            case .separator:
                menu.addItem(.separator())
            case .label:
                let item = NSMenuItem(title: e.title, action: nil, keyEquivalent: "")
                item.isEnabled = false
                menu.addItem(item)
            case .action(let run):
                let target = Action(run)
                let item = NSMenuItem(title: e.title, action: #selector(Action.fire), keyEquivalent: e.shortcut ?? "")
                if e.shortcut == " " { item.keyEquivalentModifierMask = [] }
                item.target = target
                item.representedObject = target   // NSMenuItem holds its target weakly
                item.state = e.checked ? NSControl.StateValue.on : .off
                menu.addItem(item)
            }
        }
        return menu
    }
}
#endif
