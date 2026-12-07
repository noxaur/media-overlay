import Foundation

/// The record as a remote control for whatever the Mac is playing.
/// It spins while the music plays (spinning up and coasting down like a platter), and your hand on it
/// winds the actual track forward or back.
final class Deck {
    static let rpm: Double = 12
    /// Radians the record turns per second while playing.
    static let omega: Double = rpm / 60 * 2 * .pi
    /// Seconds of the song one full turn of the record winds through by hand.
    static let secondsPerTurn: Double = 8

    let media = NowPlaying()

    var info: TrackInfo { media.info }
    var onTrackChange: ((TrackInfo) -> Void)? {
        get { media.onChange }
        set { media.onChange = newValue }
    }

    var duration: Double { media.duration }
    var isPlaying: Bool { media.playing }
    var position: Double { scrubbing ? scrubTime : media.elapsed }

    /// Visual angle of the record (radians, clockwise).
    private(set) var angle: Double = 0
    private var spin = Spring(x: 0)
    private var scrubbing = false
    private var scrubTime: Double = 0
    private var lastSeekSent: TimeInterval = 0

    func advance(dt: Double) {
        guard !scrubbing else { return }
        spin.step(to: media.playing ? 1 : 0, dt: dt, omega: media.playing ? 4 : 2.5)
        angle += dt * Deck.omega * spin.x
    }

    // MARK: hand on the record

    func grab() {
        scrubbing = true
        scrubTime = media.elapsed
        spin.x = 0; spin.v = 0
    }

    /// Turn the record by hand (radians, clockwise = forward).
    func turn(by radians: Double) {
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

    func release() {
        guard scrubbing else { return }
        scrubbing = false
        media.seek(to: scrubTime)
    }

    // MARK: transport

    func togglePlay() { media.toggle() }
    func next() { media.next() }
    func previous() { media.previous() }
    func seek(by seconds: Double) { media.seek(to: media.elapsed + seconds) }
}
