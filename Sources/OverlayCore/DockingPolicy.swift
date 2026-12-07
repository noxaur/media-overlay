import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

/// Which homes the record may have on this system, and where a throw sends it.
/// Pure geometry: no windows, no OS calls, so it is the same everywhere and easy to test.
public struct DockingPolicy: Equatable {
    public var capabilities: PlatformCapabilities
    /// Disc radius.
    public var r: CGFloat

    public init(capabilities: PlatformCapabilities, radius: CGFloat = Metrics.discDiameter / 2) {
        self.capabilities = capabilities
        self.r = radius
    }

    /// Edge tucking slides the window past the screen edge, so it needs both kinds of placement.
    public var canTuck: Bool { capabilities.freePlacement && capabilities.offscreenPlacement }
    /// The menu bar home needs a status item and a way to hang the record right under it.
    public var canLiveInMenubar: Bool { capabilities.statusArea && capabilities.freePlacement }

    public func allows(_ dock: Dock) -> Bool {
        switch dock {
        case .free: return true
        case .left, .right: return canTuck
        case .menubar: return canLiveInMenubar
        }
    }

    /// Held close enough to the menu bar that letting go drops it in.
    public func inMenubarZone(_ p: CGPoint, menuBarBottom: CGFloat?) -> Bool {
        guard canLiveInMenubar, let bottom = menuBarBottom else { return false }
        return p.y > bottom - r * 0.35
    }

    /// Where a flick carries the record.
    public func projected(_ c: CGPoint, velocity v: CGVector) -> CGPoint {
        CGPoint(x: c.x + v.dx * 0.12, y: c.y + v.dy * 0.12)
    }

    public enum Landing: Equatable {
        case menubar
        case edge(Dock, y: CGFloat)
        case free(CGPoint)
    }

    /// After a throw that didn't end on the menu bar: tuck into an edge like Picture in Picture, or settle fully on screen.
    public func landing(projected p: CGPoint, visibleFrame vf: CGRect) -> Landing {
        if canTuck {
            if p.x > vf.maxX - r * 0.35 { return .edge(.right, y: p.y) }
            if p.x < vf.minX + r * 0.35 { return .edge(.left, y: p.y) }
        }
        return .free(clampOnScreen(p, vf))
    }

    public func clampOnScreen(_ p: CGPoint, _ vf: CGRect, margin: CGFloat = 24) -> CGPoint {
        CGPoint(x: min(max(p.x, vf.minX + r + margin), vf.maxX - r - margin),
                y: min(max(p.y, vf.minY + r + margin), vf.maxY - r - margin))
    }

    /// Distance past the screen edge the record's centre goes when tucked; the tab's strip stays visible.
    public var hideDistance: CGFloat { r + 44 }

    /// Window centre for a record tucked into `side` at height `y`.
    public func tuckedCenter(side: Dock, y: CGFloat, visibleFrame vf: CGRect) -> CGPoint {
        let h = TabLayout.height / 2
        let ty = min(max(y, vf.minY + h + 12), vf.maxY - h - 12)
        let edgeX = side == .right ? vf.maxX : vf.minX
        return CGPoint(x: side == .right ? edgeX + hideDistance : edgeX - hideDistance, y: ty)
    }
}
