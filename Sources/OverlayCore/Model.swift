import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

public enum Dock: Equatable {
    case free, left, right
    /// Lives in the menu bar as a small spinning record, and hangs below it when opened.
    case menubar
    /// Tucked into a screen edge as a tab.
    public var isTucked: Bool { self == .left || self == .right }
}

/// Sizes shared by the presentation layer and the hit testing in the core.
public enum Metrics {
    public static let windowWidth: CGFloat = 660
    public static let windowHeight: CGFloat = 360
    public static let discDiameter: CGFloat = 168
    /// Diameter of the record when it lives in the menu bar.
    public static let menubarDisc: Double = 16
    public static let menubarItemWidth: CGFloat = 28

    /// The dropdown under the menu bar icon. One margin runs around everything in it, the record included.
    public static let panelMargin: CGFloat = 16
    public static let panelWidth: CGFloat = discDiameter + 2 * 60
    /// Record, title, seek bar, transport.
    public static let panelHeight: CGFloat = panelDiscInset + discDiameter + panelMargin + 36 + 12 + 32 + 4 + 44 + panelMargin - 6
    /// Gap between the panel's top edge and the record hanging in it.
    public static let panelDiscInset: CGFloat = panelMargin
    /// Gap between the menu bar and the panel.
    public static let panelGap: CGFloat = 5
}

/// Vertical layout of the stash tab, relative to its centre (y down). Shared by drawing and hit testing.
public enum TabLayout {
    public static let width: CGFloat = 44
    public static let height: CGFloat = 164
    public static let corner: CGFloat = 12
    /// Only this much of the tab is on screen; content is centred in it.
    public static let visible: CGFloat = 26
    public enum Item: Int, CaseIterable { case disc, back, play, forward }
    public static func y(_ item: Item) -> CGFloat {
        switch item {
        case .disc: return -60
        case .back: return -27
        case .play: return 0
        case .forward: return 27
        }
    }
    public static let timeY: CGFloat = 62
    public static func item(atY y: CGFloat) -> Item? {
        Item.allCases.min { abs(self.y($0) - y) < abs(self.y($1) - y) }.flatMap { abs(self.y($0) - y) <= 12 ? $0 : nil }
    }
}

/// Everything the presentation layer needs for one frame. Advanced by `OverlayController` at display rate.
public final class Model {
    public var radius: Double { Double(Metrics.discDiameter) / 2 }

    public let deck: Deck
    public let audio: AudioSource
    public let analyzer = Analyzer()
    public let place = Place.fromTimeZone()

    /// Which parts of the app are switched on. The app replaces this with flags kept in the platform's preferences.
    public var flags = FeatureFlags(store: MemoryPreferences())

    /// Called after every tick, so the presentation layer can redraw.
    public var onTick: (() -> Void)?

    public var t: Double = 0
    public var info: TrackInfo

    // Lighting
    public var light = Lighting()
    public var dayCyclePreview = false
    private var previewClock: Double = 0
    private var lastLightUpdate: Double = -10
    public var simulatedDate = Date()

    // Pose (degrees). tiltX > 0: top edge leans away. tiltY > 0: right edge leans away.
    public var tiltX = Spring(x: 0)
    public var tiltY = Spring(x: 0)
    public var lift = Spring(x: 0)          // pressed into / lifted off the "desk"
    public var bob: CGSize = .zero
    public var discAngle: Double = 0        // radians, clockwise

    // Interaction state, written by the controller.
    public var handOn = false
    public var hoverAmount = Spring(x: 0)
    public var dock: Dock = .free
    public var stash = Spring(x: 0)         // 0 = disc visible, 1 = tucked away as a tab
    public var tabSide: Dock = .right
    /// 0 = full-size record, 1 = shrunk into the menu bar icon. Between: on its way, or hovering the bar.
    public var menubar = Spring(x: 0)
    public var menubarGoal: Double = 0
    public var menubarIconOpacity: Double = 0
    /// 1 while the scribble halo flag is on; eases so switching it fades the halo instead of popping it.
    public var scribble = Spring(x: 1)
    /// How big the record draws: from full size down to the menu bar icon.
    public var discScale: Double { 1 - menubar.x * (1 - Metrics.menubarDisc / Double(Metrics.discDiameter)) }
    public var dark = false

    // Stash tab controls (TabLayout.Item raw values).
    public var pressedButton: Int?

    // The vinyl turntable (see Turntable).
    public var vinyl = true
    /// The cover printed across the whole record, not just the label.
    public var pictureDisc = false
    /// Where the deck body sits around the record (radians, counter-clockwise, screen y up). π/2 = on top.
    public var deckAngle = Spring(x: .pi / 2)
    public var deckAngleGoal: Double = .pi / 2
    /// 1 while the deck is shown with the record; it folds away in the menu bar and the edge tab.
    public var deckPresence = Spring(x: 1)
    /// Stylus position along its radius (see `Turntable.stylus`), and how far the arm is lifted (0 = in the groove).
    public var armTravel = Spring(x: Double(Turntable.rest))
    public var armLift = Spring(x: 0.3)
    /// Set while a hand holds the arm: where the stylus is being held.
    public var armHeld: Double?
    /// Put back on its rest by hand; stays there until the music plays again.
    public var armParked = false
    /// The front button being held down (0 previous, 1 next).
    public var pressedDeckButton: Int?
    /// The system output volume (0…1), or nil when there's no volume to turn.
    public var outputLevel: Double?
    /// The volume knob's position, 0…1, following `outputLevel`.
    public var knob = Spring(x: 0.5)
    /// The start dial on the deck: 0 off, 1 on.
    public var dialTurn = Spring(x: 0)

    public static let demo = ProcessInfo.processInfo.environment["MO_DEMO"] != nil

    /// Defaults to no player and silence, which is what the icon renderer wants.
    public init(media: MediaController = NullMedia(), audio: AudioSource = SilentAudio()) {
        deck = Deck(media: media)
        self.audio = audio
        info = .nothing
        media.onChange = { [weak self] info in self?.info = info }
    }

    public func tick(dt: Double, edgeLean: CGVector, cursor: CGVector?, pressPoint: CGVector?) {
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
            let dist = hypot(Double(c.dx), Double(c.dy))
            let near = exp(-max(0, dist - r) / (r * 0.9))
            let far = 0.25
            let k = max(near, far * (1 - near))
            let nx = max(-1.4, min(1.4, Double(c.dx) / r))
            let ny = max(-1.4, min(1.4, Double(c.dy) / r))
            // The turntable tilts far less under the cursor than the CD, so its controls stay put to click.
            let gain = vinyl ? 0.35 : 1.0
            targetY += (10 + 12 * near) * nx * k * gain
            targetX += (10 + 12 * near) * ny * k * gain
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
        stepDeck(dt: dt)
        menubar.step(to: menubarGoal, dt: dt, omega: 10, damping: 0.8)
        scribble.step(to: flags.isOn(.scribble) ? 1 : 0, dt: dt, omega: 9)
        onTick?()
    }

    private func stepDeck(dt: Double) {
        deckPresence.step(to: vinyl && dock == .free ? 1 : 0, dt: dt, omega: 12)
        deckAngle.step(to: deckAngleGoal, dt: dt, omega: 9, damping: 1)

        let media = deck.media
        if deck.isPlaying { armParked = false }
        let progress = deck.duration > 0 ? deck.position / deck.duration : 0
        let groove = Double(Turntable.stylus(progress: progress))
        // Where the arm is headed, and how high it sits once it's there.
        let travel: Double, settled: Double
        if let held = armHeld {
            travel = held; settled = 0.55
        } else if !media.hasTrack || (armParked && !deck.isPlaying) {
            travel = Double(Turntable.rest); settled = 0.3     // parked on its rest
        } else {
            travel = groove; settled = deck.isPlaying ? 0 : 1   // cued up while paused
        }
        // A cue lever's order: lift, then glide while raised, then set down within half a point of the groove.
        // A critically damped spring trails a steady glide by 2·speed/omega, so a short track's lag isn't a jump.
        let glide = deck.isPlaying && deck.duration > 0 ? Double(Turntable.grooveOuter - Turntable.grooveInner) / deck.duration : 0
        let away = armHeld == nil && abs(armTravel.x - travel) > 0.5 + 2 * glide / 7
        let lift = away ? 1 : settled
        if away && armLift.x < 0.85 {
            armTravel.v = 0                                   // the carriage waits for the arm to come up
        } else {
            armTravel.step(to: travel, dt: dt, omega: armHeld == nil ? 7 : 30, damping: 1)
        }
        dialTurn.step(to: deck.isPlaying ? 1 : 0, dt: dt, omega: 14, damping: 1)
        knob.step(to: outputLevel ?? 0.5, dt: dt, omega: 22, damping: 1)
        // Like a damped cue lever: the arm snaps up, then sinks slowly into the groove.
        armLift.step(to: lift, dt: dt, omega: lift > armLift.x ? 16 : 5.5, damping: 1)
    }

    public func toggleDayCycle() {
        dayCyclePreview.toggle()
        lastLightUpdate = -10
    }
}
