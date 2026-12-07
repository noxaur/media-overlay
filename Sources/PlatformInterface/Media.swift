import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// Cover art as encoded image bytes. The presentation layer decodes it once and keeps the result in `decoded`.
public final class Artwork {
    public let data: Data
    /// Whatever image object the presentation layer made from `data` (an NSImage on macOS).
    public var decoded: AnyObject?
    public init(data: Data) { self.data = data }
}

public struct TrackInfo {
    public var title: String
    public var artist: String
    public var artwork: Artwork?

    public init(title: String, artist: String, artwork: Artwork?) {
        self.title = title
        self.artist = artist
        self.artwork = artwork
    }

    public static let nothing = TrackInfo(title: "Nothing playing", artist: "", artwork: nil)
}

/// Whatever the computer is playing, and a remote control for it.
/// macOS: the system Now Playing service. Linux: MPRIS.
public protocol MediaController: AnyObject {
    var info: TrackInfo { get }
    /// The player's name, when known ("Spotify", "Firefox").
    var appName: String? { get }
    var isPlaying: Bool { get }
    var duration: Double { get }
    /// Current position in seconds, extrapolated between updates.
    var elapsed: Double { get }
    var onChange: ((TrackInfo) -> Void)? { get set }

    func toggle()
    func next()
    func previous()
    func seek(to seconds: Double)
    /// Bring the player to the front.
    func showApp()
}

extension MediaController {
    public var hasTrack: Bool { info.title != TrackInfo.nothing.title }
}

/// Playback position between updates from the player: the last reported position plus time since, at the playback rate.
public struct PlaybackClock {
    public var playing = false
    public var duration: Double = 0
    private var base: Double = 0
    private var stamp: TimeInterval = Date().timeIntervalSince1970
    /// Playback speed; anything not positive counts as normal speed.
    public var rate: Double = 1 { didSet { if rate <= 0 { rate = 1 } } }

    public init() {}

    public var elapsed: Double {
        var e = base
        if playing { e += (Date().timeIntervalSince1970 - stamp) * rate }
        return duration > 0 ? min(max(0, e), duration) : max(0, e)
    }

    /// The player reported `position` as of `time` (now when nil).
    public mutating func report(position: Double, at time: TimeInterval? = nil) {
        base = position
        stamp = time ?? Date().timeIntervalSince1970
    }

    /// Freeze the extrapolated position as the new base, e.g. before toggling play.
    public mutating func rebase() { report(position: elapsed) }

    /// Clamp a seek target to the track.
    public func clampSeek(_ seconds: Double) -> Double {
        duration > 0 ? min(max(0, seconds), duration - 0.5) : max(0, seconds)
    }
}

/// No player: used when the platform has no media service, and for rendering the app icon.
public final class NullMedia: MediaController {
    public init() {}
    public var info: TrackInfo { .nothing }
    public var appName: String? { nil }
    public var isPlaying: Bool { false }
    public var duration: Double { 0 }
    public var elapsed: Double { 0 }
    public var onChange: ((TrackInfo) -> Void)?
    public func toggle() {}
    public func next() {}
    public func previous() {}
    public func seek(to seconds: Double) {}
    public func showApp() {}
}
