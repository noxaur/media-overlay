import AppKit
import SwiftUI
import simd

struct Spring {
    var x: Double
    var v: Double = 0
    mutating func step(to target: Double, dt: Double, omega: Double, damping: Double = 1) {
        let a = omega * omega * (target - x) - 2 * damping * omega * v
        v += a * dt
        x += v * dt
    }
}

enum Dock: Equatable {
    case free, left, right
    /// Lives in the menu bar as a small spinning record, and hangs below it when opened.
    case menubar
    /// Tucked into a screen edge as a tab.
    var isTucked: Bool { self == .left || self == .right }
}

/// Everything the renderer needs for one frame. Updated by `OverlayController` at display rate.
final class Model: ObservableObject {
    static let windowWidth: CGFloat = 660
    static let windowHeight: CGFloat = 300
    static let discDiameter: CGFloat = 168
    var radius: Double { Double(Model.discDiameter) / 2 }

    // Created on first use, so rendering the icon never starts the bridge or asks for audio permission.
    lazy var deck: Deck = {
        let d = Deck()
        d.onTrackChange = { [weak self] info in self?.info = info }
        return d
    }()
    lazy var audio = SystemAudio()
    let analyzer = Analyzer()
    let place = Place.fromTimeZone()

    var t: Double = 0
    var info: TrackInfo

    // Lighting
    var light = Lighting()
    var dayCyclePreview = false
    private var previewClock: Double = 0
    private var lastLightUpdate: Double = -10
    var simulatedDate = Date()

    // Pose (degrees). tiltX > 0: top edge leans away. tiltY > 0: right edge leans away.
    var tiltX = Spring(x: 0)
    var tiltY = Spring(x: 0)
    var lift = Spring(x: 0)          // pressed into / lifted off the "desk"
    var bob: CGSize = .zero
    var discAngle: Double = 0        // radians, clockwise

    // Interaction state, written by the controller.
    var handOn = false
    var hoverAmount = Spring(x: 0)
    var dock: Dock = .free
    var stash = Spring(x: 0)         // 0 = disc visible, 1 = tucked away as a tab
    var tabSide: Dock = .right
    /// 0 = full-size record, 1 = shrunk into the menu bar icon. Between: on its way, or hovering the bar.
    var menubar = Spring(x: 0)
    var menubarGoal: Double = 0
    var menubarIconOpacity: Double = 0
    /// How big the record draws: from full size down to the menu bar icon.
    var discScale: Double { 1 - menubar.x * (1 - MenubarIcon.disc / Double(Model.discDiameter)) }
    var dark = false

    // Stash tab controls (TabLayout.Item raw values).
    var pressedButton: Int?


    static let demo = ProcessInfo.processInfo.environment["MO_DEMO"] != nil

    init() {
        info = .nothing
    }

    func tick(dt: Double, edgeLean: CGVector, cursor: CGVector?, pressPoint: CGVector?) {
        t += dt
        analyzer.update(from: audio, dt: dt)

        // Light: real sky, or a whole day squeezed into 40 seconds.
        if dayCyclePreview {
            previewClock += dt
            simulatedDate = Date().addingTimeInterval(previewClock * 86400 / 40)
            light = Lighting.at(simulatedDate, place: place)
        } else if t - lastLightUpdate > 5 {
            previewClock = 0
            // MO_HOURS_OFFSET=6 shifts the sky six hours ahead (handy for checking daylight at night).
            let shift = Double(ProcessInfo.processInfo.environment["MO_HOURS_OFFSET"] ?? "") ?? 0
            simulatedDate = Date().addingTimeInterval(shift * 3600)
            light = Lighting.at(simulatedDate, place: place)
            lastLightUpdate = t
        }

        // The record spins with the music and follows your hand when you wind it.
        deck.advance(dt: dt)
        discAngle = deck.angle
        if Model.demo {
            // MO_DEMO=1: the default cover, always spinning (for README captures).
            info = TrackInfo(title: "", artist: "", artwork: nil)
            discAngle = t * Deck.omega
        }

        // Organic drift: slow incommensurate wobble, a little faster with the music.
        let lvl = Double(analyzer.level)
        let driftX = 1.6 * sin(t * 0.31) + 0.9 * sin(t * 0.73 + 1.3)
        let driftY = 1.6 * sin(t * 0.27 + 2.1) + 0.9 * sin(t * 0.61 + 0.4)

        // Near head-on, leaning slightly toward the nearest screen edge.
        var targetY = 7 * Double(edgeLean.dx) + driftY
        var targetX = 5 * Double(edgeLean.dy) + driftX

        // Mouse tilt: the side under the cursor sinks, fading out away from the disc.
        if let c = cursor {
            let r = radius
            let dist = hypot(c.dx, c.dy)
            let near = exp(-max(0, Double(dist) - r) / (r * 0.9))
            let far = 0.25
            let k = max(near, far * (1 - near))
            let nx = max(-1.4, min(1.4, Double(c.dx) / r))
            let ny = max(-1.4, min(1.4, Double(c.dy) / r))
            targetY += (10 + 12 * near) * nx * k
            targetX += (10 + 12 * near) * ny * k
            hoverAmount.step(to: near, dt: dt, omega: 8)
        } else {
            hoverAmount.step(to: 0, dt: dt, omega: 6)
        }
        if let p = pressPoint {
            // A hand on the record pushes that side down a little more.
            targetY += 5 * Double(p.dx) / radius
            targetX += 5 * Double(p.dy) / radius
        }
        tiltX.step(to: targetX, dt: dt, omega: 7.5, damping: 0.55)
        tiltY.step(to: targetY, dt: dt, omega: 7.5, damping: 0.55)
        lift.step(to: handOn ? -1 : hoverAmount.x * 0.6, dt: dt, omega: 12, damping: 0.6)

        bob = CGSize(width: 2.2 * sin(t * 0.47 + 0.8),
                     height: 3.5 * sin(t * 0.83) + 1.2 * sin(t * 1.9) - 2 * lvl)

        stash.step(to: dock.isTucked ? 1 : 0, dt: dt, omega: 11)
        menubar.step(to: menubarGoal, dt: dt, omega: 10, damping: 0.8)
        objectWillChange.send()
    }

    func toggleDayCycle() {
        dayCyclePreview.toggle()
        lastLightUpdate = -10
    }
}


