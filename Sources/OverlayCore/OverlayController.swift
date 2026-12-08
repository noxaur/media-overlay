import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

/// Runs the frame loop and turns pointer input into window motion or platter motion.
/// Talks to the system only through `Platform`, `OverlaySurface` and `StatusAreaItem`.
public final class OverlayController: OverlayInputHandler {
    public let model: Model
    public let platform: Platform
    public let surface: OverlaySurface
    public let policy: DockingPolicy

    private var lastTime: Double = 0
    private var now: Double = 0

    // Window centre in screen coordinates, animated with springs when not dragged.
    private var cx = Spring(x: 0), cy = Spring(x: 0)
    private var target = CGPoint.zero
    private var dragging = false

    private enum Grab {
        case none, window(offset: CGVector), platter(lastAngle: Double), tab(start: CGPoint, startCenter: CGPoint, item: TabLayout.Item?)
        // The vinyl turntable.
        case arm(offset: CGFloat), deckBody(offset: Double), dial, deckButton(Int), volume(lastAngle: Double?)
    }
    private var grab: Grab = .none
    private var mouseDownAt: CGPoint = .zero
    private var moved = false
    private var velocity = CGVector.zero
    private var lastDragPoint: CGPoint = .zero
    private var lastDragTime: Double = 0
    private var pressPoint: CGVector?
    private var scrollReleaseAt: Double = 0

    // Menu bar mode.
    private var statusItem: StatusAreaItem?
    /// The dropdown the record opens into, made with the status item.
    private var statusPanel: StatusPanel?
    private var menubarOpen = false
    private var clickAway: AnyObject?
    /// When a click elsewhere last closed the dropdown, so the same click landing on the icon doesn't reopen it.
    private var closedByClickAwayAt: Double = -1
    private static let menubarKey = "livesInMenubar"
    /// The system volume, turned by the deck's knob.
    private lazy var volume: OutputVolume? = platform.makeVolume()
    private var lastVolumeRead: Double = -1
    /// The level the knob was last turned to, and when: a turn goes on from there, not from a stepped device's rounding.
    private var volumeIntent: (level: Double, at: Double)?
    private var flagWatch: AnyObject?
    /// The flags the dropdown was built from.
    private var panelFlags: [Bool] = []

    private var r: CGFloat { Metrics.discDiameter / 2 }

    public init(model: Model, platform: Platform, surface: OverlaySurface) {
        self.model = model
        self.platform = platform
        self.surface = surface
        policy = DockingPolicy(capabilities: platform.capabilities)
        surface.input = self
        syncRecordStyle()

        // Start near the right edge, a little above centre.
        let vf = platform.mainDisplay?.visibleFrame ?? CGRect(x: 0, y: 0, width: 1440, height: 900)
        let start = CGPoint(x: vf.maxX - r - 70, y: vf.midY + vf.height * 0.12)
        cx.x = start.x; cy.x = start.y
        target = start
        place()
        let env = ProcessInfo.processInfo.environment
        if policy.canLiveInMenubar && env["MO_START_MENUBAR_OPEN"] != nil {
            // For screenshots: start in the menu bar with the dropdown open.
            enterMenubar(animated: false)
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.6) { [weak self] in self?.openFromMenubar() }
        } else if policy.canLiveInMenubar && platform.preferences.bool(Self.menubarKey) {
            enterMenubar(animated: false)
        } else {
            surface.show()
            if ProcessInfo.processInfo.environment["MO_START_STASHED"] != nil { toggleStash() }
        }

        flagWatch = model.flags.observe { [weak self] in self?.flagsChanged() }

        // Runs while the surface is hidden too, so the menu bar icon keeps spinning.
        platform.startFrameClock { [weak self] t in self?.frame(at: t) }
    }

    // MARK: frame loop

    private func frame(at time: Double) {
        now = time
        let dt = lastTime == 0 ? 1.0 / 60 : min(1.0 / 20, max(1.0 / 240, now - lastTime))
        lastTime = now

        if model.dock == .menubar && !menubarOpen, let a = statusItem?.anchor {
            // Home is the icon; follow it if the menu bar rearranges.
            target = a
            if !surface.isVisible { cx.x = a.x; cy.x = a.y; cx.v = 0; cy.v = 0 }
        }

        if !dragging && surface.isVisible {
            let omega: Double = model.dock == .free ? 13 : model.dock == .menubar ? 15 : 16
            cx.step(to: target.x, dt: dt, omega: omega, damping: 0.85)
            cy.step(to: target.y, dt: dt, omega: model.dock == .menubar ? 15 : 13, damping: 0.85)
            place()
        }

        if model.dock == .menubar {
            model.menubarIconOpacity = menubarOpen ? 1 : smoothstep(0.75, 0.97, model.menubar.x)
            // Fully shrunk onto the icon: the floating record is gone, only the menu bar is left.
            if !menubarOpen && !dragging && model.menubar.x > 0.985 && surface.isVisible
                && hypot(cx.x - target.x, cy.x - target.y) < 2 {
                surface.hide()
            }
        } else {
            model.menubarIconOpacity = 0
        }

        // Keep the knob where the system volume is (it changes from the keyboard too), unless a hand is on it.
        if model.vinyl, now - lastVolumeRead > 0.3 {
            lastVolumeRead = now
            if case .volume = grab {} else { model.outputLevel = volume?.level }
        }

        if scrollReleaseAt > 0 && now > scrollReleaseAt {
            scrollReleaseAt = 0
            model.deck.release()
            model.handOn = false
        }

        let mouse = platform.mouseLocation
        let center = CGPoint(x: cx.x, y: cy.x)
        let rel = CGVector(dx: mouse.x - center.x, dy: mouse.y - center.y)
        let dist = hypot(rel.dx, rel.dy)

        // Clicks fall through everywhere except on the disc (or the tab when stashed).
        if !dragging {
            let hit: Bool
            switch model.dock {
            case .free: hit = dist < r * 1.18 || overDeck(rel)
            case .menubar: hit = menubarOpen && model.menubar.x < 0.3 && dist < r * 1.18 && !overMenuBar(mouse)
            case .left, .right: hit = tabRect().contains(mouse)
            }
            if surface.passesClicksThrough == hit { surface.passesClicksThrough = !hit }
        }

        model.dark = surface.prefersDark
        model.tick(dt: dt,
                   edgeLean: edgeLean(center),
                   cursor: model.dock.isTucked || overDeckControls(rel) ? nil : rel,
                   pressPoint: pressPoint)
    }

    private func place() {
        surface.setOrigin(CGPoint(x: (cx.x - Metrics.windowWidth / 2).rounded(), y: (cy.x - Metrics.windowHeight / 2).rounded()))
    }

    /// On the wooden deck or its arm (vinyl skin only).
    private func overDeck(_ rel: CGVector) -> Bool {
        guard model.vinyl, model.deckPresence.x > 0.5 else { return false }
        let a = model.deckAngle.x
        return Turntable.hitsBody(rel, angle: a) || Turntable.hitsKnob(rel, angle: a) || Turntable.hitsArm(rel, angle: a, stylus: CGFloat(model.armTravel.x))
    }

    /// Over the deck's body, keys, knob or motor: hold the tilt still so they don't move under the pointer.
    private func overDeckControls(_ rel: CGVector) -> Bool {
        guard model.vinyl, model.dock == .free, model.deckPresence.x > 0.5 else { return false }
        let a = model.deckAngle.x
        return Turntable.hitsBody(rel, angle: a) || Turntable.hitsDial(rel, angle: a) || Turntable.hitsKnob(rel, angle: a)
            || Turntable.button(at: rel, angle: a) != nil
    }

    private func tabItem(at p: CGPoint) -> TabLayout.Item? { TabLayout.item(atY: -(p.y - cy.x)) }

    /// -1...1 in each axis: how far the disc sits toward a screen edge.
    private func edgeLean(_ c: CGPoint) -> CGVector {
        guard let vf = platform.display(at: c)?.visibleFrame else { return .zero }
        let nx = (c.x - vf.midX) / (vf.width / 2)
        let ny = (c.y - vf.midY) / (vf.height / 2)
        func shape(_ v: CGFloat) -> CGFloat { let a = min(1, abs(v)); return (v < 0 ? -1 : 1) * a * a * (3 - 2 * a) }
        return CGVector(dx: shape(nx), dy: shape(ny))
    }

    private func tabRect() -> CGRect {
        let h = TabLayout.height
        let tabX = model.tabSide == .right ? cx.x - (r + 48) : cx.x + (r + 48)
        return CGRect(x: tabX - 22, y: cy.x - h / 2, width: 44, height: h)
    }

    /// In the menu bar strip itself, where the icon has to keep getting its clicks.
    private func overMenuBar(_ p: CGPoint) -> Bool {
        guard let bottom = platform.display(at: p)?.menuBarBottom else { return false }
        return p.y >= bottom
    }

    /// On the status icon, give or take a few points.
    private func overStatusIcon(_ p: CGPoint) -> Bool {
        guard let a = statusItem?.anchor else { return false }
        return overMenuBar(p) && abs(p.x - a.x) <= Metrics.menubarItemWidth / 2 + 6
    }

    private func inMenubarZone(_ p: CGPoint) -> Bool {
        policy.inMenubarZone(p, menuBarBottom: platform.display(at: p)?.menuBarBottom)
    }

    // MARK: input

    public func pointerDown(_ e: PointerEvent) {
        let p = e.location
        let c = CGPoint(x: cx.x, y: cy.x)
        let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
        let d = hypot(rel.dx, rel.dy)
        mouseDownAt = p
        moved = false
        velocity = .zero
        lastDragPoint = p
        lastDragTime = e.timestamp
        dragging = true

        if model.dock.isTucked {
            let item = tabItem(at: p)
            grab = .tab(start: p, startCenter: CGPoint(x: cx.x, y: cy.x), item: item)
            if let item { model.pressedButton = item.rawValue }
            return
        }
        if model.vinyl && model.dock == .free && model.deckPresence.x > 0.5 && !e.altHeld {
            let a = model.deckAngle.x
            if let b = Turntable.button(at: rel, angle: a) {
                grab = .deckButton(b)
                model.pressedDeckButton = b
                return
            }
            if Turntable.hitsDial(rel, angle: a) {
                // The volume knob: turn it. A click without turning still starts and stops, like a push knob.
                grab = .volume(lastAngle: nil)     // no turning until the pointer has really moved
                surface.setCursor(.grabbing)
                return
            }
            if Turntable.hitsKnob(rel, angle: a) {
                grab = .dial
                return
            }
            if Turntable.hitsArm(rel, angle: a, stylus: CGFloat(model.armTravel.x)) {
                // Lift the arm off the record to move it, like cueing by hand.
                // Keep the grab point where it is on the arm, so taking hold doesn't move the stylus.
                grab = .arm(offset: CGFloat(model.armTravel.x) - Turntable.local(rel, angle: a).along)
                model.armHeld = model.armTravel.x
                // Let go of a scroll wind first, so its delayed seek can't undo the cue.
                if scrollReleaseAt > 0 { scrollReleaseAt = 0; model.deck.release(); model.handOn = false }
                surface.setCursor(.grabbing)
                return
            }
            if Turntable.hitsBody(rel, angle: a) {
                // Swing the deck around the record to another side.
                grab = .deckBody(offset: model.deckAngleGoal - atan2(Double(rel.dy), Double(rel.dx)))
                surface.setCursor(.grabbing)
                return
            }
        }
        if e.altHeld || d < r * 0.40 || d > r {
            // Hub, outer halo, or ⌥: pick up the whole thing.
            grab = .window(offset: CGVector(dx: c.x - p.x, dy: c.y - p.y))
            surface.setCursor(.grabbing)
        } else {
            // Label area: put a hand on the record.
            grab = .platter(lastAngle: atan2(Double(rel.dy), Double(rel.dx)))
            model.deck.grab()
            model.handOn = true
            pressPoint = CGVector(dx: rel.dx, dy: rel.dy)
            surface.setCursor(.grabbing)
        }
    }

    public func pointerDragged(_ e: PointerEvent) {
        let p = e.location
        if hypot(p.x - mouseDownAt.x, p.y - mouseDownAt.y) > 3 { moved = true }
        let dtE = max(1.0 / 240, e.timestamp - lastDragTime)
        let inst = CGVector(dx: (p.x - lastDragPoint.x) / dtE, dy: (p.y - lastDragPoint.y) / dtE)
        velocity = CGVector(dx: velocity.dx * 0.6 + inst.dx * 0.4, dy: velocity.dy * 0.6 + inst.dy * 0.4)
        lastDragPoint = p
        lastDragTime = e.timestamp

        switch grab {
        case .window(let off):
            cx.x = p.x + off.dx; cy.x = p.y + off.dy
            // Pulled clear of its dropdown: the card folds away and the record is yours to place.
            if menubarOpen, let panel = statusPanel, panel.isVisible, hypot(cx.x - target.x, cy.x - target.y) > 90 {
                panel.hide()
            }
            cx.v = velocity.dx; cy.v = velocity.dy
            place()
            // Held up against the menu bar: the record starts to shrink, ready to drop in.
            let armed = inMenubarZone(CGPoint(x: cx.x, y: cy.x))
            model.menubarGoal = armed ? 0.45 : 0
            statusItem?.isHighlighted = armed
        case .platter(let last):
            let c = CGPoint(x: cx.x, y: cy.x)
            let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
            let a = atan2(Double(rel.dy), Double(rel.dx))
            let delta = remainder(a - last, 2 * .pi)
            // Screen angles grow counter-clockwise; the record plays forward clockwise.
            model.deck.turn(by: -delta)
            pressPoint = rel
            grab = .platter(lastAngle: a)
        case .arm(let offset):
            // A lifted arm plays nothing: it only moves. Where it's set down decides what happens.
            let c = CGPoint(x: cx.x, y: cy.x)
            let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
            let a = min(max(Turntable.local(rel, angle: model.deckAngle.x).along + offset, Turntable.grooveInner), Turntable.rest)
            model.armHeld = Double(a)
        case .deckBody(let off):
            let c = CGPoint(x: cx.x, y: cy.x)
            let goal = atan2(Double(p.y - c.y), Double(p.x - c.x)) + off
            // Keep the angle continuous so it never spins the long way round.
            model.deckAngleGoal = goal + 2 * .pi * ((model.deckAngleGoal - goal) / (2 * .pi)).rounded()
        case .dial: break
        case .volume(let last):
            // Only a real turn changes the volume: below the drag threshold it's still a click.
            guard moved else { break }
            let c = CGPoint(x: cx.x, y: cy.x)
            let rel = CGVector(dx: p.x - c.x, dy: p.y - c.y)
            // Right over the knob's centre the angle means nothing (crossing it flips it half a turn): start afresh past it.
            guard !Turntable.nearDialCentre(rel, angle: model.deckAngle.x) else { grab = .volume(lastAngle: nil); break }
            let ang = Turntable.dialAngle(at: rel, angle: model.deckAngle.x)
            if let last { turnVolume(by: remainder(ang - last, 2 * .pi) / Turntable.dialSweep) }
            grab = .volume(lastAngle: ang)
        case .deckButton: if moved { model.pressedDeckButton = nil }
        case .tab(let start, let sc, _):
            model.pressedButton = nil
            // Slide it along the screen edge, or pull it out sideways.
            cx.x = sc.x + (p.x - start.x); cx.v = velocity.dx
            cy.x = sc.y + (p.y - start.y); cy.v = velocity.dy
            place()
        case .none: break
        }
    }

    public func pointerUp(_ e: PointerEvent) {
        let p = e.location
        dragging = false
        pressPoint = nil
        defer { grab = .none; surface.setCursor(.arrow) }

        switch grab {
        case .platter:
            model.deck.release()
            model.handOn = false
            if !moved { model.deck.togglePlay() }
        case .window:
            if !moved { model.deck.togglePlay(); target = CGPoint(x: cx.x, y: cy.x); return }
            settle(afterThrowWith: velocity)
        case .arm:
            let a = CGFloat(model.armHeld ?? model.armTravel.x)
            model.armHeld = nil
            if !moved {
                model.deck.togglePlay()
            } else if a > Turntable.dropLimit {
                // Put back on its rest: the music stops where it was.
                model.armParked = true
                if model.deck.isPlaying { model.deck.togglePlay() }
            } else {
                // Set down on the record: it plays from that groove (anywhere past the outer groove means the start).
                model.armParked = false
                if model.deck.duration > 0 {
                    model.deck.seek(to: Turntable.progress(stylus: min(a, Turntable.grooveOuter)) * model.deck.duration)
                }
                if !model.deck.isPlaying { model.deck.togglePlay() }
            }
        case .deckBody:
            // Settles square on the nearest side.
            let q = Double.pi / 2
            model.deckAngleGoal = (model.deckAngleGoal / q).rounded() * q
        case .dial:
            if !moved { model.deck.togglePlay() }
        case .volume:
            if !moved { model.deck.togglePlay() }
        case .deckButton(let b):
            model.pressedDeckButton = nil
            if !moved { b == 0 ? model.deck.previous() : model.deck.next() }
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

    public func scrolled(_ e: ScrollEvent) {
        guard !model.dock.isTucked else { return }
        let mouse = platform.mouseLocation
        if model.vinyl && model.dock == .free && model.deckPresence.x > 0.5,
           Turntable.hitsDial(CGVector(dx: mouse.x - cx.x, dy: mouse.y - cy.x), angle: model.deckAngle.x) {
            // Scrolling over the knob turns it.
            let d = (e.precise ? e.dy : e.dy * 8) - (e.precise ? e.dx : e.dx * 8)
            turnVolume(by: d * 0.006)
            return
        }
        guard model.flags.isOn(.scrollToWind) else { return }
        if case .arm = grab { return }     // momentum scrolling mustn't wind the record under a held arm
        // Two-finger swipe nudges the record like a finger on the edge.
        let dx = e.precise ? e.dx : e.dx * 8
        let dy = e.precise ? e.dy : e.dy * 8
        let amount = (abs(dx) > abs(dy) ? -dx : dy) * 0.012
        if !model.handOn { model.deck.grab(); model.handOn = true }
        model.deck.turn(by: amount)
        scrollReleaseAt = now + 0.14
    }

    public func key(_ k: KeyPress) -> Bool {
        switch k {
        case .space: model.deck.togglePlay()
        case .escape where model.dock == .menubar: closeToMenubar()
        case .escape: return false
        case .left: model.deck.seek(by: -5)
        case .right: model.deck.seek(by: 5)
        case .character("d"): model.toggleDayCycle()
        case .character("h"): toggleStash()
        case .character("m"): toggleMenubar()
        case .character("v"): toggleVinyl()
        case .character("p"): togglePictureDisc()
        case .character("q"): platform.quit()
        case .character(",") where platform.hasSettings: platform.openSettings()
        case .character: return false
        }
        return true
    }

    // MARK: docking

    private func settle(afterThrowWith v: CGVector) {
        let c = CGPoint(x: cx.x, y: cy.x)
        guard let vf = platform.display(at: c)?.visibleFrame else { return }
        let projected = policy.projected(c, velocity: v)

        // Dropped on (or flung at) the menu bar: become a menu bar app.
        if inMenubarZone(c) || inMenubarZone(projected) {
            if model.dock == .menubar { closeToMenubar() } else { enterMenubar(animated: true) }
            return
        }
        if model.dock == .menubar {
            // A small nudge leaves it hanging under the menu bar; a real pull takes it out.
            if menubarOpen && hypot(c.x - target.x, c.y - target.y) < 90 && hypot(v.dx, v.dy) < 600 {
                openFromMenubar()   // back into its dropdown, which comes back if it had folded away
                return
            }
            leaveMenubar()
        }
        switch policy.landing(projected: projected, visibleFrame: vf) {
        case .edge(let side, let y):
            model.tabSide = side
            stash(side, y: y)
        case .free(let p):
            model.dock = .free
            target = model.vinyl ? mountOnWall(projected: projected, landing: p, visibleFrame: vf) : p
        case .menubar:
            enterMenubar(animated: true)
        }
    }

    /// Vinyl: dropped up against a screen edge, the deck turns to face that edge ("the wall")
    /// and the record sits flush with it, so the body hangs off screen and only the record and its arm show.
    private func mountOnWall(projected c: CGPoint, landing p: CGPoint, visibleFrame vf: CGRect) -> CGPoint {
        let gaps: [(Double, CGFloat)] = [
            (0, vf.maxX - (c.x + r)), (.pi, c.x - r - vf.minX),
            (.pi / 2, vf.maxY - (c.y + r)), (-.pi / 2, c.y - r - vf.minY),
        ]
        guard let (side, gap) = gaps.min(by: { $0.1 < $1.1 }), gap < 44 else { return p }
        let goal = side + 2 * .pi * ((model.deckAngleGoal - side) / (2 * .pi)).rounded()
        model.deckAngleGoal = goal
        // The body's top shows above its back edge, so leave room for it against the edge.
        let flush: CGFloat = 3 + Turntable.bodyHeight * 0.6
        var t = p
        switch side {
        case 0: t.x = vf.maxX - r - flush
        case .pi: t.x = vf.minX + r + flush
        case .pi / 2: t.y = vf.maxY - r - flush
        default: t.y = vf.minY + r + flush
        }
        return t
    }

    /// The display a tucked record belongs to. Its centre hangs past the edge, maybe over a neighbouring
    /// display; the tab itself is on the record's own.
    private func tabDisplay(_ side: Dock) -> Display? {
        let edge = side == .right ? cx.x - policy.hideDistance - 1 : cx.x + policy.hideDistance + 1
        return platform.display(at: CGPoint(x: edge, y: cy.x))
    }

    private func stash(_ side: Dock, y: CGFloat? = nil) {
        let c = CGPoint(x: cx.x, y: cy.x)
        let display = model.dock.isTucked ? tabDisplay(model.dock) : platform.display(at: c)
        guard side.isTucked, policy.canTuck, let vf = display?.visibleFrame else { return }
        target = policy.tuckedCenter(side: side, y: y ?? cy.x, visibleFrame: vf)
        model.dock = side
        let limit = side == .right ? vf.maxX + policy.hideDistance : vf.minX - policy.hideDistance
        cx.x = side == .right ? min(cx.x, limit) : max(cx.x, limit)
    }

    private func unstash() {
        let side = model.dock
        guard let vf = tabDisplay(side)?.visibleFrame else { return }
        model.dock = .free
        target = CGPoint(x: side == .left ? vf.minX + r + 60 : vf.maxX - r - 60, y: cy.x)
    }

    // MARK: menu bar

    private func enterMenubar(animated: Bool) {
        guard policy.canLiveInMenubar else { return }
        if statusItem == nil {
            guard let item = platform.makeStatusItem() else { return }
            item.onClick = { [weak self] in self?.menubarClicked() }
            item.onContextMenu = { [weak self] in self?.contextMenu() ?? [] }
            statusItem = item
            makeStatusPanel()
        }
        model.dock = .menubar
        menubarOpen = false
        model.menubarGoal = 1
        statusItem?.isHighlighted = false
        surface.level = .aboveMenus
        endClickAway()
        platform.preferences.set(true, for: Self.menubarKey)
        if let a = statusItem?.anchor { target = a }
        if !animated {
            model.menubar.x = 1
            model.menubarIconOpacity = 1
            surface.hide()
        }
    }

    private func leaveMenubar() {
        endClickAway()
        statusPanel?.hide()
        statusPanel = nil
        statusItem = nil
        menubarOpen = false
        model.dock = .free
        model.menubarGoal = 0
        surface.level = .floating
        platform.preferences.set(false, for: Self.menubarKey)
        if !surface.isVisible { surface.show() }
    }

    /// The icon is a toggle: open drops the record into its dropdown, a second click puts it back.
    private func menubarClicked() {
        if menubarOpen {
            closeToMenubar()
        } else if ProcessInfo.processInfo.systemUptime - closedByClickAwayAt > 0.35 {
            openFromMenubar()
        }
    }

    /// Drops the record down out of the icon, hanging just under the menu bar.
    private func openFromMenubar() {
        guard model.dock == .menubar, let a = statusItem?.anchor, let display = platform.display(at: a) else { return }
        // Without the bar's geometry, hang it from the top of the usable area.
        let bottom = display.menuBarBottom ?? display.visibleFrame.maxY
        let vf = display.visibleFrame
        menubarOpen = true
        model.menubarGoal = 0
        statusItem?.isHighlighted = true
        if let panel = statusPanel {
            // Drop into the top of the dropdown card, which hangs from the menu bar under the icon.
            let half = Metrics.panelWidth / 2
            let x = min(max(a.x, vf.minX + half + 8), vf.maxX - half - 8)
            let top = bottom - Metrics.panelGap
            panel.show(topCenter: CGPoint(x: x, y: top))
            target = CGPoint(x: x, y: top - Metrics.panelDiscInset - r)
        } else {
            target = CGPoint(x: min(max(a.x, vf.minX + r + 24), vf.maxX - r - 24), y: bottom - r - 36)
        }
        if !surface.isVisible {
            cx.x = a.x; cy.x = a.y; cx.v = 0; cy.v = 0
            place()
            surface.show()
        }
        // A click anywhere else puts it back, like a menu.
        endClickAway()
        clickAway = platform.monitorClicksElsewhere { [weak self] in
            guard let self, !self.overStatusIcon(self.platform.mouseLocation) else { return }   // the icon toggles itself
            self.closedByClickAwayAt = ProcessInfo.processInfo.systemUptime
            self.closeToMenubar()
        }
    }

    private func closeToMenubar() {
        guard model.dock == .menubar else { return }
        menubarOpen = false
        model.menubarGoal = 1
        statusItem?.isHighlighted = false
        statusPanel?.hide()
        endClickAway()
        if let a = statusItem?.anchor { target = a }
    }

    private func endClickAway() { clickAway = nil }

    private var currentPanelFlags: [Bool] { [model.flags.isOn(.menubarCard), model.flags.isOn(.liquidGlass)] }

    private func makeStatusPanel() {
        panelFlags = currentPanelFlags
        statusPanel = model.flags.isOn(.menubarCard) ? platform.makeStatusPanel() : nil
        statusPanel?.input = self
    }

    // MARK: flags

    private func flagsChanged() {
        syncRecordStyle()
        // The dropdown is built from flags (whether there is one, what it's made of): rebuild it closed.
        if statusItem != nil, currentPanelFlags != panelFlags {
            if menubarOpen { closeToMenubar() }
            statusPanel?.hide()
            makeStatusPanel()
        }
    }

    public func toggleMenubar() {
        if model.dock == .menubar {
            leaveMenubar()
            let c = CGPoint(x: cx.x, y: cy.x)
            if let vf = platform.display(at: c)?.visibleFrame {
                target = CGPoint(x: min(max(c.x, vf.minX + r + 24), vf.maxX - r - 24), y: vf.maxY - r - 90)
            }
        } else if policy.canLiveInMenubar {
            if model.dock.isTucked { model.dock = .free }
            enterMenubar(animated: true)
        }
    }

    public func toggleStash() {
        guard model.dock != .menubar, policy.canTuck else { return }
        if model.dock == .free {
            let c = CGPoint(x: cx.x, y: cy.x)
            let vf = platform.display(at: c)?.visibleFrame ?? .zero
            let side: Dock = c.x > vf.midX ? .right : .left
            model.tabSide = side
            stash(side)
        } else {
            unstash()
        }
    }

    private func turnVolume(by d: Double) {
        guard let volume else { return }
        // Go on from the last turn while it's fresh; otherwise from what the output says now (it may have changed from the keyboard).
        let base = volumeIntent.flatMap { now - $0.at < 0.4 ? $0.level : nil } ?? volume.level ?? model.knob.x
        let v = min(1, max(0, base + d))
        volumeIntent = (v, now)
        volume.set(v)
        // Show what the output actually took; a fixed-volume output reports no level.
        model.outputLevel = volume.level
    }

    /// The record's look comes from flags: vinyl on its turntable (macOS draws it; elsewhere it stays a CD),
    /// and the picture disc.
    private func syncRecordStyle() {
        model.vinyl = model.flags.isOn(.vinyl)
        model.pictureDisc = model.vinyl && model.flags.isOn(.pictureDisc)
        if !model.vinyl { model.armHeld = nil; model.pressedDeckButton = nil }
    }

    public func toggleVinyl() { model.flags.toggle(.vinyl) }
    public func togglePictureDisc() { model.flags.toggle(.pictureDisc) }

    // MARK: menu

    public func contextMenu() -> [MenuEntry] {
        var m: [MenuEntry] = []
        let deck = model.deck
        let media = deck.media
        if media.hasTrack {
            m.append(.label([media.info.title, media.info.artist].filter { !$0.isEmpty }.joined(separator: " — ")))
        }
        m.append(MenuEntry(deck.isPlaying ? "Pause" : "Play", shortcut: " ") { deck.togglePlay() })
        m.append(MenuEntry("Previous track") { deck.previous() })
        m.append(MenuEntry("Next track") { deck.next() })
        if let app = media.appName {
            m.append(MenuEntry("Show \(app)") { media.showApp() })
        }
        m.append(.separator)
        m.append(MenuEntry("Preview a full day of light", shortcut: "d", checked: model.dayCyclePreview) { [weak self] in
            self?.model.toggleDayCycle()
        })
        m.append(.label("\(model.light.label) · \(model.place.name)"))
        let flags = model.flags
        if flags.available.contains(.vinyl) && !flags.isLocked(.vinyl) {
            m.append(MenuEntry("Vinyl", shortcut: "v", checked: model.vinyl) { [weak self] in self?.toggleVinyl() })
            if model.vinyl && !flags.isLocked(.pictureDisc) {
                m.append(MenuEntry("Picture disc", shortcut: "p", checked: model.pictureDisc) { [weak self] in self?.togglePictureDisc() })
            }
        }
        m.append(.separator)
        if model.dock != .menubar && policy.canTuck {
            m.append(MenuEntry(model.dock == .free ? "Tuck into edge" : "Bring back", shortcut: "h") { [weak self] in self?.toggleStash() })
        }
        if policy.canLiveInMenubar {
            let home = platform.statusAreaName
            m.append(MenuEntry(model.dock == .menubar ? "Take out of \(home)" : "Keep in \(home)", shortcut: "m") { [weak self] in
                self?.toggleMenubar()
            })
        }
        m.append(.separator)
        if platform.hasSettings {
            m.append(MenuEntry("Settings…", shortcut: ",") { [weak self] in self?.platform.openSettings() })
        } else {
            // No settings window here: the flags live in the menu.
            m.append(.label("Feature flags"))
            for f in flags.available {
                if flags.isLocked(f) {
                    m.append(.label("\(f.title): \(flags.isOn(f) ? "on" : "off") (MO_FLAG_\(f.id))"))
                } else {
                    m.append(MenuEntry(f.title, checked: flags.isOn(f)) { flags.toggle(f) })
                }
            }
            if flags.anyChanged { m.append(MenuEntry("Reset flags") { flags.resetAll() }) }
            m.append(.separator)
        }
        m.append(MenuEntry("Quit", shortcut: "q") { [weak self] in self?.platform.quit() })
        return m
    }
}
