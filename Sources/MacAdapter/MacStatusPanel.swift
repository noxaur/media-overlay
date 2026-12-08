#if os(macOS)
import AppKit
import PlatformInterface

/// A borderless popover-style panel that hangs under the menu bar: frosted, rounded, with a real window shadow.
final class DropdownPanel: NSPanel {
    weak var handler: OverlayInputHandler?

    init(size: CGSize) {
        super.init(contentRect: NSRect(origin: .zero, size: size),
                   styleMask: [.borderless, .nonactivatingPanel],
                   backing: .buffered, defer: false)
        isOpaque = false
        backgroundColor = .clear
        hasShadow = true
        // Just under the record's window (pop-up menu level), so the record drops in on top of the card.
        level = NSWindow.Level(rawValue: NSWindow.Level.popUpMenu.rawValue - 1)
        isFloatingPanel = true
        hidesOnDeactivate = false
        isMovable = false
        animationBehavior = .none
        collectionBehavior = [.canJoinAllSpaces, .fullScreenAuxiliary, .stationary, .ignoresCycle, .transient]
    }

    override var canBecomeKey: Bool { true }
    override var canBecomeMain: Bool { false }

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

    override func cancelOperation(_ sender: Any?) { _ = handler?.key(.escape) }
}

/// The menu bar dropdown on macOS: a `DropdownPanel` holding `content` on a menu-material background.
final class MacStatusPanel: StatusPanel {
    private let panel: DropdownPanel
    private let size: CGSize
    private var hiding = false

    var input: OverlayInputHandler? {
        get { panel.handler }
        set { panel.handler = newValue }
    }

    init(size: CGSize, content: NSView, glass: Bool = true) {
        self.size = size
        panel = DropdownPanel(size: size)

        let radius: CGFloat = 22
        let frame = NSRect(origin: .zero, size: size)
        content.frame = frame
        content.autoresizingMask = [.width, .height]
        if #available(macOS 26, *), glass {
            // Liquid Glass, like the system's own menu bar popovers.
            let glass = NSGlassEffectView(frame: frame)
            glass.cornerRadius = radius
            glass.contentView = content
            panel.contentView = glass
            panel.hasShadow = false   // the glass draws its own edge; a window shadow shows square corners
        } else {
            let blur = NSVisualEffectView(frame: frame)
            blur.material = .popover
            blur.blendingMode = .behindWindow
            blur.state = .active
            blur.maskImage = Self.roundedMask(radius: radius)
            blur.addSubview(content)
            panel.contentView = blur
        }
    }

    deinit { panel.orderOut(nil) }

    var isVisible: Bool { panel.isVisible && !hiding }

    func show(topCenter: CGPoint) {
        hiding = false
        let origin = CGPoint(x: (topCenter.x - size.width / 2).rounded(), y: (topCenter.y - size.height).rounded())
        let wasVisible = panel.isVisible
        panel.setFrameOrigin(origin)
        if !wasVisible { panel.alphaValue = 0 }
        panel.orderFrontRegardless()
        panel.makeKey()
        NSAnimationContext.runAnimationGroup { ctx in
            ctx.duration = 0.16
            ctx.timingFunction = CAMediaTimingFunction(name: .easeOut)
            panel.animator().alphaValue = 1
        }
    }

    func hide() {
        guard panel.isVisible, !hiding else { return }
        hiding = true
        NSAnimationContext.runAnimationGroup({ ctx in
            ctx.duration = 0.14
            ctx.timingFunction = CAMediaTimingFunction(name: .easeIn)
            panel.animator().alphaValue = 0
        }, completionHandler: { [weak self] in
            guard let self, self.hiding else { return }
            self.panel.orderOut(nil)
            self.hiding = false
        })
    }

    private static func roundedMask(radius: CGFloat) -> NSImage {
        let edge = radius * 2 + 1
        let image = NSImage(size: NSSize(width: edge, height: edge), flipped: false) { rect in
            NSColor.black.setFill()
            NSBezierPath(roundedRect: rect, xRadius: radius, yRadius: radius).fill()
            return true
        }
        image.capInsets = NSEdgeInsets(top: radius, left: radius, bottom: radius, right: radius)
        image.resizingMode = .stretch
        return image
    }
}
#endif
