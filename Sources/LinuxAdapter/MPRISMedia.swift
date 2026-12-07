import Foundation
#if canImport(FoundationNetworking)
import FoundationNetworking
#endif
import PlatformInterface

/// One line from `playerctl --follow`, split on the unit separator.
struct MPRISUpdate: Equatable {
    static let separator = "\u{1F}"
    /// The template handed to `playerctl --format`; `parse` reads its output.
    static let format = ["status", "playerInstance", "playerName", "xesam:title", "xesam:artist", "mpris:length", "position", "mpris:artUrl"]
        .map { "{{\($0)}}" }.joined(separator: separator)

    var playing: Bool
    /// For `playerctl -p` and the D-Bus name, e.g. "firefox.instance_1_42".
    var instance: String
    /// Shown to people, e.g. "spotify".
    var player: String
    var title: String
    var artist: String
    var duration: Double
    var position: Double
    var artURL: String

    static func parse(_ line: String) -> MPRISUpdate? {
        let f = line.components(separatedBy: separator)
        guard f.count == 8 else { return nil }
        // playerctl reports lengths and positions in microseconds.
        func seconds(_ s: String) -> Double { (Double(s.trimmingCharacters(in: .whitespaces)) ?? 0) / 1_000_000 }
        return MPRISUpdate(playing: f[0] == "Playing", instance: f[1], player: f[2], title: f[3], artist: f[4],
                           duration: seconds(f[5]), position: seconds(f[6]), artURL: f[7])
    }
}

/// Whatever Linux is playing, over MPRIS. Uses `playerctl`, which ships with Omarchy and most desktops,
/// rather than linking a D-Bus library.
public final class MPRISMedia: MediaController {
    public private(set) var info = TrackInfo.nothing
    public private(set) var appName: String?
    public var onChange: ((TrackInfo) -> Void)?
    public var isPlaying: Bool { clock.playing }
    public var duration: Double { clock.duration }
    public var elapsed: Double { clock.elapsed }

    /// False when playerctl isn't installed.
    public let available: Bool

    private let playerctl: String?
    private var clock = PlaybackClock()
    private var instance: String?
    private var artURL = ""
    private var follower: StreamingProcess?
    private var lines = LineBuffer()

    public init() {
        playerctl = which("playerctl")
        available = playerctl != nil
        follow()
    }

    // MARK: commands

    public func toggle() {
        clock.rebase()
        clock.playing.toggle()
        command("play-pause")
    }

    public func next() { command("next") }
    public func previous() { command("previous") }

    public func seek(to seconds: Double) {
        let s = clock.clampSeek(seconds)
        clock.report(position: s)
        command("position", String(format: "%.3f", s))
    }

    public func showApp() {
        guard let instance, let dbus = which("dbus-send") else { return }
        runDetached(dbus, ["--session", "--type=method_call", "--dest=org.mpris.MediaPlayer2.\(instance)",
                           "/org/mpris/MediaPlayer2", "org.mpris.MediaPlayer2.Raise"])
    }

    private func command(_ args: String...) {
        guard let playerctl else { return }
        runDetached(playerctl, (instance.map { ["-p", $0] } ?? []) + args)
    }

    // MARK: following the player

    private func follow() {
        guard let playerctl else { return }
        follower = StreamingProcess(playerctl, ["--follow", "metadata", "--format", MPRISUpdate.format], onData: { [weak self] d in
            DispatchQueue.main.async { self?.consume(d) }
        }, onExit: { [weak self] in
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self?.follow() }
        })
    }

    private func consume(_ d: Data) {
        for line in lines.append(d) {
            if let u = MPRISUpdate.parse(line) { apply(u) } else if line.isEmpty { apply(nil) }
        }
    }

    /// nil: the player went away.
    func apply(_ u: MPRISUpdate?) {
        guard let u, !u.title.isEmpty else {
            let had = info.title != TrackInfo.nothing.title
            info = .nothing
            clock.playing = false
            instance = nil
            appName = nil
            artURL = ""
            if had { onChange?(info) }
            return
        }
        instance = u.instance
        appName = u.player.isEmpty ? nil : u.player.prefix(1).uppercased() + u.player.dropFirst()
        clock.playing = u.playing
        clock.duration = u.duration
        clock.report(position: u.position)

        let changed = u.title != info.title || u.artist != info.artist || u.artURL != artURL
        info.title = u.title
        info.artist = u.artist
        if u.artURL != artURL {
            artURL = u.artURL
            info.artwork = nil
            loadArtwork(u.artURL)
        }
        if changed { onChange?(info) }
    }

    private func loadArtwork(_ string: String) {
        guard let url = URL(string: string) else { return }
        let deliver: (Data?) -> Void = { [weak self] data in
            DispatchQueue.main.async {
                guard let self, let data, !data.isEmpty, self.artURL == string else { return }
                self.info.artwork = Artwork(data: data)
                self.onChange?(self.info)
            }
        }
        if url.isFileURL {
            DispatchQueue.global(qos: .utility).async { deliver(try? Data(contentsOf: url)) }
        } else if url.scheme == "https" || url.scheme == "http" {
            URLSession.shared.dataTask(with: url) { data, _, _ in deliver(data) }.resume()
        }
    }
}
