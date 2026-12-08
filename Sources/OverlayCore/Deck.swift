import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

/// The record as a remote control for whatever the computer is playing.
/// It spins while the music plays (spinning up and coasting down like a platter), and your hand on it
/// winds the actual track forward or back.
public final class Deck {
    public static let rpm: Double = 12
    /// Radians the record turns per second while playing.
    public static let omega: Double = rpm / 60 * 2 * .pi
    /// Seconds of the song one full turn of the record winds through by hand.
    public static let secondsPerTurn: Double = 8

    public let media: MediaController

    public init(media: MediaController) {
        self.media = media
    }

    public var info: TrackInfo { media.info }
    public var duration: Double { media.duration }
    public var isPlaying: Bool { media.isPlaying }
    public var position: Double { scrubbing ? scrubTime : media.elapsed }

    /// Visual angle of the record (radians, clockwise).
    public private(set) var angle: Double = 0
    private var spin = Spring(x: 0)
    private var scrubbing = false
    private var scrubTime: Double = 0
    private var lastSeekSent: TimeInterval = 0

    public func advance(dt: Double) {
        guard !scrubbing else { return }
        spin.step(to: media.isPlaying ? 1 : 0, dt: dt, omega: media.isPlaying ? 4 : 2.5)
        angle += dt * Deck.omega * spin.x
    }

    // MARK: hand on the record

    public func grab() {
        scrubbing = true
        scrubTime = media.elapsed
        spin.x = 0; spin.v = 0
    }

    /// Turn the record by hand (radians, clockwise = forward).
    public func turn(by radians: Double) {
        guard scrubbing else { return }
        angle += radians
        var t = scrubTime + radians / (2 * .pi) * Deck.secondsPerTurn
        if duration > 0 { t = min(max(0, t), duration) } else { t = max(0, t) }
        scrubTime = t
        // Wind the real track as you go, without flooding the player.
        let now = Date().timeIntervalSince1970
        if now - lastSeekSent > 0.15 {
            media.seek(to: t)
            lastSeekSent = now
        }
    }

    /// Hold the track at a time, as when the arm is moved by hand (PROTOTYPE vinyl skin).
    public func scrub(to t: Double) {
        if !scrubbing { grab() }
        scrubTime = duration > 0 ? min(max(0, t), duration) : max(0, t)
        let now = Date().timeIntervalSince1970
        if now - lastSeekSent > 0.15 {
            media.seek(to: scrubTime)
            lastSeekSent = now
        }
    }

    public func release() {
        guard scrubbing else { return }
        scrubbing = false
        media.seek(to: scrubTime)
    }

    // MARK: transport

    public func togglePlay() { media.toggle() }
    public func next() { media.next() }
    public func previous() { media.previous() }
    public func seek(by seconds: Double) { media.seek(to: media.elapsed + seconds) }
    public func seek(to seconds: Double) { media.seek(to: seconds) }
}
