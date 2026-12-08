import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

// Coordinates throughout are global screen points with the origin at the bottom left and y growing upward
// (the macOS convention). Adapters for y-down systems (X11, Wayland) flip at their boundary.

// MARK: displays

public struct Display {
    public var frame: CGRect
    /// The part not covered by the menu bar, dock, panels or bars.
    public var visibleFrame: CGRect
    /// Bottom edge of the menu bar or top panel, when the display has one.
    public var menuBarBottom: CGFloat?

    public init(frame: CGRect, visibleFrame: CGRect, menuBarBottom: CGFloat?) {
        self.frame = frame
        self.visibleFrame = visibleFrame
        self.menuBarBottom = menuBarBottom
    }
}

// MARK: input

public struct PointerEvent {
    public var location: CGPoint
    /// Seconds, on the same clock as the frame timestamps.
    public var timestamp: Double
    /// ⌥ on macOS, Alt elsewhere: pick up the whole record wherever you grab it.
    public var altHeld: Bool

    public init(location: CGPoint, timestamp: Double, altHeld: Bool = false) {
        self.location = location
        self.timestamp = timestamp
        self.altHeld = altHeld
    }
}

public struct ScrollEvent {
    public var dx: Double
    public var dy: Double
    /// Trackpad (pixel) deltas rather than mouse wheel lines.
    public var precise: Bool

    public init(dx: Double, dy: Double, precise: Bool) {
        self.dx = dx
        self.dy = dy
        self.precise = precise
    }
}

public enum KeyPress: Equatable {
    case space, escape, left, right
    case character(String)
}

/// What the adapters hand user input to. Implemented by the shared core.
public protocol OverlayInputHandler: AnyObject {
    func pointerDown(_ e: PointerEvent)
    func pointerDragged(_ e: PointerEvent)
    func pointerUp(_ e: PointerEvent)
    func scrolled(_ e: ScrollEvent)
    /// Returns false when the key means nothing here.
    func key(_ k: KeyPress) -> Bool
    func contextMenu() -> [MenuEntry]
}

// MARK: menus

/// A platform-neutral menu row; each adapter draws it with native menus.
public struct MenuEntry {
    public enum Kind {
        case action(() -> Void)
        case label
        case separator
    }
    public var title: String
    public var kind: Kind
    public var shortcut: String?
    public var checked: Bool

    public init(_ title: String, shortcut: String? = nil, checked: Bool = false, action: @escaping () -> Void) {
        self.title = title
        self.kind = .action(action)
        self.shortcut = shortcut
        self.checked = checked
    }

    public static func label(_ title: String) -> MenuEntry {
        MenuEntry(title: title, kind: .label)
    }

    public static let separator = MenuEntry(title: "", kind: .separator)

    private init(title: String, kind: Kind) {
        self.title = title
        self.kind = kind
        self.checked = false
    }
}

// MARK: windows

public enum SurfaceLevel { case floating, aboveMenus }
public enum PointerCursor { case arrow, grabbing }

/// The transparent, borderless, always-on-top window the record floats in.
public protocol OverlaySurface: AnyObject {
    var input: OverlayInputHandler? { get set }
    var isVisible: Bool { get }
    /// When true, clicks fall through to whatever is underneath.
    var passesClicksThrough: Bool { get set }
    var level: SurfaceLevel { get set }
    var prefersDark: Bool { get }
    /// Bottom-left corner of the window.
    func setOrigin(_ p: CGPoint)
    func show()
    func hide()
    func setCursor(_ c: PointerCursor)
}

/// The record's home in the menu bar or system tray.
public protocol StatusAreaItem: AnyObject {
    /// Centre of the icon in screen coordinates, once it is on screen.
    var anchor: CGPoint? { get }
    var isHighlighted: Bool { get set }
    var onClick: (() -> Void)? { get set }
    var onContextMenu: (() -> [MenuEntry])? { get set }
}

/// The dropdown under the menu bar icon: a frosted card the record drops into, with the track and its controls.
/// Sits just below the record's own window, so the record floats on top of it.
public protocol StatusPanel: AnyObject {
    /// Gets the keys typed while the panel is key.
    var input: OverlayInputHandler? { get set }
    var isVisible: Bool { get }
    /// Shows the panel with the middle of its top edge at `topCenter`.
    func show(topCenter: CGPoint)
    func hide()
}
