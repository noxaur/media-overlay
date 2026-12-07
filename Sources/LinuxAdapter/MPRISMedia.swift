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

/// Which of several MPRIS players the record follows: the one you hear. Stay on the current player while it plays;
/// otherwise take whichever most recently started playing; with nothing playing, keep the current one so it can resume.
struct PlayerSelection {
    private(set) var players: [String: MPRISUpdate] = [:]
    private(set) var current: String?
    /// When each player last started playing, as a running count.
    private var startedAt: [String: Int] = [:]
    /// When each player's position was reported, so a cached one can be carried forward on a switch.
    private(set) var reportedAt: [String: TimeInterval] = [:]
    private var clock = 0

    var chosen: MPRISUpdate? { current.flatMap { players[$0] } }

    /// One player changed. A player with no title (a stopped browser tab) doesn't count.
    mutating func update(_ u: MPRISUpdate) {
        record(u)
        choose()
    }

    /// Every player there is right now, from `playerctl --all-players`; the ones missing have gone away.
    mutating func sync(_ all: [MPRISUpdate]) {
        let present = Set(all.map(\.instance))
        for name in players.keys where !present.contains(name) { players[name] = nil }
        all.forEach { record($0) }
        choose()
    }

    private mutating func record(_ u: MPRISUpdate) {
        let wasPlaying = players[u.instance]?.playing ?? false
        players[u.instance] = u.title.isEmpty ? nil : u
        reportedAt[u.instance] = u.title.isEmpty ? nil : Date().timeIntervalSince1970
        if u.playing && !wasPlaying && !u.title.isEmpty {
            clock += 1
            startedAt[u.instance] = clock
        }
    }

    private mutating func choose() {
        if let c = current, players[c]?.playing == true { return }
        if let latest = players.values.filter(\.playing).max(by: { startedAt[$0.instance, default: 0] < startedAt[$1.instance, default: 0] }) {
            current = latest.instance
        } else if current == nil || players[current!] == nil {
            current = players.keys.sorted().first
        }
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
    private var lines = RecordFramer()
    private var selection = PlayerSelection()
    private var syncing = false

    public convenience init() { self.init(following: true) }

    /// `following: false` builds one that never starts playerctl, for tests.
    init(following: Bool) {
        playerctl = following ? which("playerctl") : nil
        available = playerctl != nil
        follow()
        // Following only reports changes; a player that quits says nothing, so look at the whole list now and then.
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self] in self?.periodicSync() }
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

    /// Follows every player, not just playerctl's pick, which sticks to the first player it sees
    /// even while it is paused and another one plays.
    private func follow() {
        guard let playerctl else { return }
        sync()
        follower = StreamingProcess(playerctl, ["--all-players", "--follow", "metadata", "--format", MPRISUpdate.format], onData: { [weak self] d in
            DispatchQueue.main.async { self?.consume(d) }
        }, onExit: { [weak self] in
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self?.follow() }
        })
    }

    private func periodicSync() {
        sync()
        DispatchQueue.main.asyncAfter(deadline: .now() + 10) { [weak self] in self?.periodicSync() }
    }

    /// Every player's state at once.
    private func sync() {
        guard let playerctl, !syncing else { return }
        syncing = true
        runCapturing(playerctl, ["--all-players", "metadata", "--format", MPRISUpdate.format]) { [weak self] out in
            guard let self else { return }
            self.syncing = false
            var framer = RecordFramer()
            self.selection.sync(framer.append(out + Data([0x0A])).compactMap { $0.flatMap(MPRISUpdate.parse) })
            self.apply(self.selection.chosen)
        }
    }

    private func consume(_ d: Data) {
        for record in lines.append(d) {
            guard let line = record else { sync(); continue }
            if let u = MPRISUpdate.parse(line) {
                let before = selection.current
                selection.update(u)
                // Only the chosen player's own news (or a new choice) moves the clock; others' updates don't.
                if selection.current != before || u.instance == selection.current {
                    apply(selection.chosen, at: selection.chosen.flatMap { selection.reportedAt[$0.instance] })
                }
            }
        }
    }

    /// nil: the player went away.
    /// `at`: when the player reported `u.position`; now when nil.
    func apply(_ u: MPRISUpdate?, at reported: TimeInterval? = nil) {
        guard let u, !u.title.isEmpty else {
            let had = info.title != TrackInfo.nothing.title
            info = .nothing
            clock = PlaybackClock()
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
        clock.report(position: u.position, at: reported)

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
