import AppKit
import SwiftUI

/// A borderless, transparent, always-on-top panel that may sit partly off screen.
final class OverlayPanel: NSPanel {
    init(width: CGFloat, height: CGFloat) {
        super.init(contentRect: NSRect(x: 0, y: 0, width: width, height: height),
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

/// Owns the panel, runs the frame loop and turns mouse input into window motion or platter motion.
final class OverlayController: NSObject {
    let model = Model()
    let panel: OverlayPanel
    private let input: InputView
    private var displayLink: CADisplayLink?
    private var lastTime: CFTimeInterval = 0

    // Window centre in screen coordinates, animated with springs when not dragged.
    private var cx = Spring(x: 0), cy = Spring(x: 0)
    private var target = CGPoint.zero
    private var dragging = false

    private enum Grab { case none, window(offset: CGVector), platter(lastAngle: Double), tab(start: CGPoint, startCenter: CGPoint, item: TabLayout.Item?) }
    private var grab: Grab = .none
    private var mouseDownAt: CGPoint = .zero
    private var moved = false
    private var velocity = CGVector.zero
    private var lastDragPoint: CGPoint = .zero
    private var lastDragTime: CFTimeInterval = 0
    private var pressPoint: CGVector?
    private var scrollReleaseAt: CFTimeInterval = 0

    // Menu bar mode.
    private var menubarItem: MenubarItem?
    private var menubarOpen = false
    private var clickAway: Any?
    private static let menubarKey = "livesInMenubar"

    private var r: CGFloat { Model.discDiameter / 2 }
    private var hideDistance: CGFloat { r + 44 }

    override init() {
        let w = Model.windowWidth, h = Model.windowHeight
        panel = OverlayPanel(width: w, height: h)
        input = InputView(frame: NSRect(x: 0, y: 0, width: w, height: h))
        super.init()

        let host = NSHostingView(rootView: DiscScene(m: model))
        host.frame = input.bounds
        host.autoresizingMask = [.width, .height]
        let container = NSView(frame: input.bounds)
        container.addSubview(host)
        container.addSubview(input)
        panel.contentView = container
        input.controller = self

        // Start near the right edge, a little above centre.
        let screen = NSScreen.main ?? NSScreen.screens[0]
        let vf = screen.visibleFrame
        let start = CGPoint(x: vf.maxX - r - 70, y: vf.midY + vf.height * 0.12)
        cx.x = start.x; cy.x = start.y
        target = start
        place()
        if UserDefaults.standard.bool(forKey: Self.menubarKey) {
            enterMenubar(animated: false)
        } else {
            panel.orderFrontRegardless()
            if ProcessInfo.processInfo.environment["MO_START_STASHED"] != nil { toggleStash() }
        }

        // Tied to the screen rather than the panel, so the menu bar icon keeps spinning while the panel is hidden.
        let link = screen.displayLink(target: self, selector: #selector(frame(_:)))
        link.add(to: .main, forMode: .common)
        displayLink = link
    }

    // MARK: frame loop

    @objc private func frame(_ link: CADisplayLink) {
        let now = link.timestamp
        let dt = lastTime == 0 ? 1.0 / 60 : min(1.0 / 20, max(1.0 / 240, now - lastTime))
        lastTime = now

        if model.dock == .menubar && !menubarOpen, let a = menubarItem?.anchor {
            // Home is the icon; follow it if the menu bar rearranges.
            target = a
            if !panel.isVisible { cx.x = a.x; cy.x = a.y; cx.v = 0; cy.v = 0 }
        }

        if !dragging && panel.isVisible {
            let omega: Double = model.dock == .free ? 13 : model.dock == .menubar ? 15 : 16
            cx.step(to: target.x, dt: dt, omega: omega, damping: 0.85)
            cy.step(to: target.y, dt: dt, omega: model.dock == .menubar ? 15 : 13, damping: 0.85)
            place()
        }

        if model.dock == .menubar {
            model.menubarIconOpacity = menubarOpen ? 1 : smoothstep(0.75, 0.97, model.menubar.x)
            // Fully shrunk onto the icon: the floating record is gone, only the menu bar is left.
            if !menubarOpen && !dragging && model.menubar.x > 0.985 && panel.isVisible
                && hypot(cx.x - target.x, cy.x - target.y) < 2 {
                panel.orderOut(nil)
            }
        } else {
            model.menubarIconOpacity = 0
        }

        if scrollReleaseAt > 0 && now > scrollReleaseAt {
            scrollReleaseAt = 0
            model.deck.release()
            model.handOn = false
        }

        let mouse = NSEvent.mouseLocation
        let center = CGPoint(x: cx.x, y: cy.x)
        let rel = CGVector(dx: mouse.x - center.x, dy: mouse.y - center.y)
        let dist = hypot(rel.dx, rel.dy)

        // Clicks fall through everywhere except on the disc (or the tab when stashed).
        if !dragging {
            let hit: Bool
            switch model.dock {
            case .free: hit = dist < r * 1.18
            case .menubar: hit = menubarOpen && model.menubar.x < 0.3 && dist < r * 1.18
            case .left, .right: hit = tabRect().contains(mouse)
            }
            if panel.ignoresMouseEvents == hit { panel.ignoresMouseEvents = !hit }
        }

        model.dark = panel.effectiveAppearance.bestMatch(from: [.darkAqua, .aqua]) == .darkAqua
        model.tick(dt: dt,
                   edgeLean: edgeLean(center),
                   cursor: model.dock.isTucked ? nil : rel,
                   pressPoint: pressPoint)
    }

    private func place() {
        panel.setFrameOrigin(NSPoint(x: (cx.x - Model.windowWidth / 2).rounded(), y: (cy.x - Model.windowHeight / 2).rounded()))
    }

    private func tabItem(at p: CGPoint) -> TabLayout.Item? { TabLayout.item(atY: -(p.y - cy.x)) }

    /// -1...1 in each axis: how far the disc sits toward a screen edge.
    private func edgeLean(_ c: CGPoint) -> CGVector {
        guard let vf = screen(for: c)?.visibleFrame else { return .zero }
        let nx = (c.x - vf.midX) / (vf.width / 2)
        let ny = (c.y - vf.midY) / (vf.height / 2)
        func shape(_ v: CGFloat) -> CGFloat { let a = min(1, abs(v)); return (v < 0 ? -1 : 1) * a * a * (3 - 2 * a) }
        return CGVector(dx: shape(nx), dy: shape(ny))
    }

    private func screen(for p: CGPoint) -> NSScreen? {
        NSScreen.screens.first { $0.frame.contains(p) }
            ?? NSScreen.screens.min { dist($0.frame, p) < dist($1.frame, p) }
    }

    private func dist(_ f: CGRect, _ p: CGPoint) -> CGFloat {
        hypot(max(f.minX - p.x, 0, p.x - f.maxX), max(f.minY - p.y, 0, p.y - f.maxY))
    }

    private func tabRect() -> CGRect {
        let h = TabLayout.height
        let tabX = model.tabSide == .right ? cx.x - (r + 48) : cx.x + (r + 48)
        return CGRect(x: tabX - 22, y: cy.x - h / 2, width: 44, height: h)
    }

    // MARK: input

    func mouseDown(at p: CGPoint, event: NSEvent) {
        let c = CGPoint(x: cx.x, y: cy.x)
        let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
        let d = hypot(rel.dx, rel.dy)
        mouseDownAt = p
        moved = false
        velocity = .zero
        lastDragPoint = p
        lastDragTime = event.timestamp
        dragging = true

        if model.dock.isTucked {
            let item = tabItem(at: p)
            grab = .tab(start: p, startCenter: CGPoint(x: cx.x, y: cy.x), item: item)
            if let item { model.pressedButton = item.rawValue }
            return
        }
        if event.modifierFlags.contains(.option) || d < r * 0.40 || d > r {
            // Hub, outer halo, or ⌥: pick up the whole thing.
            grab = .window(offset: CGVector(dx: c.x - p.x, dy: c.y - p.y))
            NSCursor.closedHand.set()
        } else {
            // Label area: put a hand on the record.
            grab = .platter(lastAngle: atan2(Double(rel.dy), Double(rel.dx)))
            model.deck.grab()
            model.handOn = true
            pressPoint = CGVector(dx: rel.dx, dy: rel.dy)
            NSCursor.closedHand.set()
        }
    }

    func mouseDragged(to p: CGPoint, event: NSEvent) {
        if hypot(p.x - mouseDownAt.x, p.y - mouseDownAt.y) > 3 { moved = true }
        let dtE = max(1.0 / 240, event.timestamp - lastDragTime)
        let inst = CGVector(dx: (p.x - lastDragPoint.x) / dtE, dy: (p.y - lastDragPoint.y) / dtE)
        velocity = CGVector(dx: velocity.dx * 0.6 + inst.dx * 0.4, dy: velocity.dy * 0.6 + inst.dy * 0.4)
        lastDragPoint = p
        lastDragTime = event.timestamp

        switch grab {
        case .window(let off):
            cx.x = p.x + off.dx; cy.x = p.y + off.dy
            cx.v = velocity.dx; cy.v = velocity.dy
            place()
            // Held up against the menu bar: the record starts to shrink, ready to drop in.
            let armed = inMenubarZone(CGPoint(x: cx.x, y: cy.x))
            model.menubarGoal = armed ? 0.45 : 0
            menubarItem?.isHighlighted = armed
        case .platter(let last):
            let c = CGPoint(x: cx.x, y: cy.x)
            let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
            let a = atan2(Double(rel.dy), Double(rel.dx))
            let delta = remainder(a - last, 2 * .pi)
            // Screen angles grow counter-clockwise; the record plays forward clockwise.
            model.deck.turn(by: -delta)
            pressPoint = rel
            grab = .platter(lastAngle: a)
        case .tab(let start, let sc, _):
            model.pressedButton = nil
            // Slide it along the screen edge, or pull it out sideways.
            cx.x = sc.x + (p.x - start.x); cx.v = velocity.dx
            cy.x = sc.y + (p.y - start.y); cy.v = velocity.dy
            place()
        case .none: break
        }
    }

    func mouseUp(at p: CGPoint, event: NSEvent) {
        dragging = false
        pressPoint = nil
        defer { grab = .none; NSCursor.arrow.set() }

        switch grab {
        case .platter:
            model.deck.release()
            model.handOn = false
            if !moved { model.deck.togglePlay() }
        case .window:
            if !moved { model.deck.togglePlay(); target = CGPoint(x: cx.x, y: cy.x); return }
            settle(afterThrowWith: velocity)
        case .tab(let start, _, let item):
            model.pressedButton = nil
            if !moved, let item, tabItem(at: p) == item {
                switch item {
                case .back: model.deck.previous()
                case .play, .disc: model.deck.togglePlay()
                case .forward: model.deck.next()
                }
                return
            }
            // Only a pull brings it back out; a click on the empty tab does nothing.
            let inward = model.dock == .right ? start.x - p.x : p.x - start.x
            if moved && inward > 40 { unstash() } else if moved { stash(model.dock, y: cy.x) }
        case .none: break
        }
    }

    func scrolled(_ event: NSEvent) {
        guard !model.dock.isTucked else { return }
        // Two-finger swipe nudges the record like a finger on the edge.
        let dx = event.hasPreciseScrollingDeltas ? event.scrollingDeltaX : event.scrollingDeltaX * 8
        let dy = event.hasPreciseScrollingDeltas ? event.scrollingDeltaY : event.scrollingDeltaY * 8
        let amount = (abs(dx) > abs(dy) ? -dx : dy) * 0.012
        if !model.handOn { model.deck.grab(); model.handOn = true }
        model.deck.turn(by: Double(amount))
        scrollReleaseAt = CACurrentMediaTime() + 0.14
    }

    // MARK: docking

    /// After a throw: tuck into an edge like Picture in Picture, or settle fully on screen.
    private func settle(afterThrowWith v: CGVector) {
        let c = CGPoint(x: cx.x, y: cy.x)
        guard let vf = screen(for: c)?.visibleFrame else { return }
        // Project where a flick would carry it.
        let projected = CGPoint(x: c.x + v.dx * 0.12, y: c.y + v.dy * 0.12)

        // Dropped on (or flung at) the menu bar: become a menu bar app.
        if inMenubarZone(c) || inMenubarZone(projected) {
            if model.dock == .menubar { closeToMenubar() } else { enterMenubar(animated: true) }
            return
        }
        if model.dock == .menubar {
            // A small nudge leaves it hanging under the menu bar; a real pull takes it out.
            if menubarOpen && hypot(c.x - target.x, c.y - target.y) < 70 && hypot(v.dx, v.dy) < 600 {
                model.menubarGoal = 0
                return
            }
            leaveMenubar()
        }
        if projected.x > vf.maxX - r * 0.35 { model.dock = .right; model.tabSide = .right }
        else if projected.x < vf.minX + r * 0.35 { model.dock = .left; model.tabSide = .left }
        else { model.dock = .free }

        if model.dock == .free {
            target = CGPoint(x: min(max(projected.x, vf.minX + r + 24), vf.maxX - r - 24),
                             y: min(max(projected.y, vf.minY + r + 24), vf.maxY - r - 24))
        } else {
            stash(model.dock, y: projected.y)
        }
    }

    private func stash(_ side: Dock, y: CGFloat? = nil) {
        let c = CGPoint(x: cx.x, y: cy.x)
        guard side != .free, let vf = screen(for: c)?.visibleFrame else { return }
        let h = TabLayout.height / 2
        let ty = min(max(y ?? cy.x, vf.minY + h + 12), vf.maxY - h - 12)
        // The tab's visible strip (26pt) is left on screen; the disc slides off past it.
        let edgeX = side == .right ? vf.maxX : vf.minX
        target = CGPoint(x: side == .right ? edgeX + hideDistance : edgeX - hideDistance, y: ty)
        model.dock = side
        if side == .right { cx.x = min(cx.x, edgeX + hideDistance) } else { cx.x = max(cx.x, edgeX - hideDistance) }
    }

    private func unstash() {
        let c = CGPoint(x: cx.x, y: cy.x)
        guard let vf = screen(for: c)?.visibleFrame else { return }
        let side = model.dock
        model.dock = .free
        target = CGPoint(x: side == .left ? vf.minX + r + 60 : vf.maxX - r - 60, y: cy.x)
    }

    // MARK: menu bar

    /// Bottom edge of the menu bar on the screen holding `p`.
    private func menuBarBottom(at p: CGPoint) -> CGFloat? {
        guard let s = screen(for: p) else { return nil }
        // An auto-hiding menu bar leaves the visible frame full height; use the bar's thickness then.
        return s.visibleFrame.maxY < s.frame.maxY - 1 ? s.visibleFrame.maxY : s.frame.maxY - NSStatusBar.system.thickness
    }

    private func inMenubarZone(_ p: CGPoint) -> Bool {
        guard let bottom = menuBarBottom(at: p) else { return false }
        return p.y > bottom - r * 0.35
    }

    private func enterMenubar(animated: Bool) {
        if menubarItem == nil {
            let item = MenubarItem(model: model)
            item.onClick = { [weak self] in self?.menubarClicked() }
            item.onRightClick = { [weak self] in self?.menu() ?? NSMenu() }
            menubarItem = item
        }
        model.dock = .menubar
        menubarOpen = false
        model.menubarGoal = 1
        menubarItem?.isHighlighted = false
        panel.level = .popUpMenu
        endClickAway()
        UserDefaults.standard.set(true, forKey: Self.menubarKey)
        if let a = menubarItem?.anchor { target = a }
        if !animated {
            model.menubar.x = 1
            model.menubarIconOpacity = 1
            panel.orderOut(nil)
        }
    }

    private func leaveMenubar() {
        endClickAway()
        menubarItem = nil
        menubarOpen = false
        model.dock = .free
        model.menubarGoal = 0
        panel.level = .floating
        UserDefaults.standard.set(false, forKey: Self.menubarKey)
        if !panel.isVisible { panel.orderFrontRegardless() }
    }

    private func menubarClicked() {
        if menubarOpen { closeToMenubar() } else { openFromMenubar() }
    }

    /// Drops the record down out of the icon, hanging just under the menu bar.
    private func openFromMenubar() {
        guard model.dock == .menubar, let a = menubarItem?.anchor,
              let vf = screen(for: a)?.visibleFrame, let bottom = menuBarBottom(at: a) else { return }
        menubarOpen = true
        model.menubarGoal = 0
        menubarItem?.isHighlighted = true
        target = CGPoint(x: min(max(a.x, vf.minX + r + 24), vf.maxX - r - 24), y: bottom - r - 36)
        if !panel.isVisible {
            cx.x = a.x; cy.x = a.y; cx.v = 0; cy.v = 0
            place()
            panel.orderFrontRegardless()
        }
        // A click anywhere else puts it back, like a menu.
        endClickAway()
        clickAway = NSEvent.addGlobalMonitorForEvents(matching: [.leftMouseDown, .rightMouseDown]) { [weak self] _ in
            self?.closeToMenubar()
        }
    }

    private func closeToMenubar() {
        guard model.dock == .menubar else { return }
        menubarOpen = false
        model.menubarGoal = 1
        menubarItem?.isHighlighted = false
        endClickAway()
        if let a = menubarItem?.anchor { target = a }
    }

    private func endClickAway() {
        if let m = clickAway { NSEvent.removeMonitor(m) }
        clickAway = nil
    }

    @objc func toggleMenubar() {
        if model.dock == .menubar {
            leaveMenubar()
            let c = CGPoint(x: cx.x, y: cy.x)
            if let vf = screen(for: c)?.visibleFrame {
                target = CGPoint(x: min(max(c.x, vf.minX + r + 24), vf.maxX - r - 24), y: vf.maxY - r - 90)
            }
        } else {
            if model.dock.isTucked { model.dock = .free }
            enterMenubar(animated: true)
        }
    }

    // MARK: menu

    func menu() -> NSMenu {
        let m = NSMenu()
        let media = model.deck.media
        if media.hasTrack {
            let now = NSMenuItem(title: [media.info.title, media.info.artist].filter { !$0.isEmpty }.joined(separator: " — "), action: nil, keyEquivalent: "")
            now.isEnabled = false
            m.addItem(now)
        }
        let play = NSMenuItem(title: model.deck.isPlaying ? "Pause" : "Play", action: #selector(togglePlay), keyEquivalent: " ")
        play.keyEquivalentModifierMask = []
        m.addItem(play)
        m.addItem(NSMenuItem(title: "Previous track", action: #selector(previousTrack), keyEquivalent: ""))
        m.addItem(NSMenuItem(title: "Next track", action: #selector(nextTrack), keyEquivalent: ""))
        if let app = media.appName {
            m.addItem(NSMenuItem(title: "Show \(app)", action: #selector(showPlayer), keyEquivalent: ""))
        }
        m.addItem(.separator())
        let cycle = NSMenuItem(title: "Preview a full day of light", action: #selector(toggleCycle), keyEquivalent: "d")
        cycle.state = model.dayCyclePreview ? .on : .off
        m.addItem(cycle)
        let info = NSMenuItem(title: "\(model.light.label) · \(model.place.name)", action: nil, keyEquivalent: "")
        info.isEnabled = false
        m.addItem(info)
        m.addItem(.separator())
        if model.dock != .menubar {
            m.addItem(NSMenuItem(title: model.dock == .free ? "Tuck into edge" : "Bring back", action: #selector(toggleStash), keyEquivalent: "h"))
        }
        m.addItem(NSMenuItem(title: model.dock == .menubar ? "Take out of menu bar" : "Keep in menu bar", action: #selector(toggleMenubar), keyEquivalent: "m"))
        m.addItem(NSMenuItem(title: "Quit", action: #selector(quit), keyEquivalent: "q"))
        for item in m.items { item.target = self }
        return m
    }

    @objc func togglePlay() { model.deck.togglePlay() }
    @objc func toggleCycle() { model.toggleDayCycle() }
    @objc func quit() { NSApp.terminate(nil) }

    @objc func toggleStash() {
        guard model.dock != .menubar else { return }
        if model.dock == .free {
            let c = CGPoint(x: cx.x, y: cy.x)
            let vf = screen(for: c)?.visibleFrame ?? .zero
            let side: Dock = c.x > vf.midX ? .right : .left
            model.tabSide = side
            stash(side)
        } else {
            unstash()
        }
    }

    @objc func previousTrack() { model.deck.previous() }
    @objc func nextTrack() { model.deck.next() }
    @objc func showPlayer() { model.deck.media.showApp() }

    func key(_ event: NSEvent) -> Bool {
        switch event.keyCode {
        case 49: model.deck.togglePlay()               // space
        case 53 where model.dock == .menubar: closeToMenubar()   // esc
        case 123: model.deck.seek(by: -5)              // ←
        case 124: model.deck.seek(by: 5)               // →
        default:
            switch event.charactersIgnoringModifiers {
            case "d": model.toggleDayCycle()
            case "h": toggleStash()
            case "m": toggleMenubar()
            case "q": quit()
            default: return false
            }
        }
        return true
    }
}

/// Transparent view on top of the SwiftUI scene that receives all mouse/keyboard/drop events.
final class InputView: NSView {
    weak var controller: OverlayController?

    override init(frame: NSRect) {
        super.init(frame: frame)
    }
    required init?(coder: NSCoder) { fatalError() }

    override var acceptsFirstResponder: Bool { true }
    override func acceptsFirstMouse(for event: NSEvent?) -> Bool { true }

    private func screenPoint(_ e: NSEvent) -> CGPoint { NSEvent.mouseLocation }

    override func mouseDown(with e: NSEvent) {
        window?.makeKey()
        window?.makeFirstResponder(self)
        controller?.mouseDown(at: screenPoint(e), event: e)
    }
    override func mouseDragged(with e: NSEvent) { controller?.mouseDragged(to: screenPoint(e), event: e) }
    override func mouseUp(with e: NSEvent) { controller?.mouseUp(at: screenPoint(e), event: e) }
    override func scrollWheel(with e: NSEvent) { controller?.scrolled(e) }
    override func keyDown(with e: NSEvent) { if controller?.key(e) != true { super.keyDown(with: e) } }

    override func rightMouseDown(with e: NSEvent) {
        guard let menu = controller?.menu() else { return }
        NSMenu.popUpContextMenu(menu, with: e, for: self)
    }
}
