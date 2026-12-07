#if os(macOS)
import AppKit
import PlatformInterface

/// Whatever the Mac is playing (Spotify, Music, a YouTube tab...), read from the system Now Playing service.
///
/// MediaRemote only talks to Apple-signed processes on macOS 15.4+, so a tiny bridge library
/// (Bridge/MediaRemoteBridge.m, shipped in the app's Resources) is loaded into /usr/bin/perl.
/// It streams JSON lines on stdout and takes commands (toggle, next, previous, seek <s>) on stdin.
public final class MediaRemoteMedia: MediaController {
    public private(set) var info = TrackInfo.nothing
    public private(set) var appName: String?
    private var pid: pid_t = 0
    private var clock = PlaybackClock()

    public var onChange: ((TrackInfo) -> Void)?
    public var isPlaying: Bool { clock.playing }
    public var duration: Double { clock.duration }
    public var elapsed: Double { clock.elapsed }

    private var process: Process?
    private var input: FileHandle?
    private var buffer = Data()

    private static let script = """
    use DynaLoader;
    my $h = DynaLoader::dl_load_file($ARGV[0], 0) or die DynaLoader::dl_error();
    my $s = DynaLoader::dl_find_symbol($h, "mediaremote_bridge_run") or die "missing symbol";
    DynaLoader::dl_install_xsub("main::run", $s);
    main::run();
    """

    public init() { launch() }

    deinit { process?.terminate() }

    // MARK: commands

    public func toggle() {
        clock.rebase()
        clock.playing.toggle()
        send("toggle")
    }

    public func next() { send("next") }
    public func previous() { send("previous") }

    public func seek(to seconds: Double) {
        let s = clock.clampSeek(seconds)
        clock.report(position: s)
        send(String(format: "seek %.3f", s))
    }

    public func showApp() {
        guard pid > 0, let app = NSRunningApplication(processIdentifier: pid) else { return }
        app.activate()
    }

    private func send(_ line: String) {
        guard let input, let data = (line + "\n").data(using: .utf8) else { return }
        try? input.write(contentsOf: data)
    }

    // MARK: bridge process

    private func launch() {
        guard let lib = Bundle.main.url(forResource: "MediaRemoteBridge", withExtension: "dylib") else {
            NSLog("MediaRemoteBridge.dylib missing from the app bundle; run scripts/bundle.sh")
            return
        }
        let p = Process()
        p.executableURL = URL(fileURLWithPath: "/usr/bin/perl")
        p.arguments = ["-e", MediaRemoteMedia.script, lib.path]
        let out = Pipe(), inp = Pipe()
        p.standardOutput = out
        p.standardInput = inp
        p.standardError = FileHandle.nullDevice
        out.fileHandleForReading.readabilityHandler = { [weak self] h in
            let d = h.availableData
            guard !d.isEmpty else { return }
            DispatchQueue.main.async { self?.consume(d) }
        }
        p.terminationHandler = { [weak self] _ in
            DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self?.launch() }
        }
        do {
            try p.run()
            process = p
            input = inp.fileHandleForWriting
        } catch {
            NSLog("could not start the Now Playing bridge: \(error)")
        }
    }

    private func consume(_ data: Data) {
        buffer.append(data)
        while let nl = buffer.firstIndex(of: 0x0A) {
            let line = buffer[buffer.startIndex..<nl]
            buffer = Data(buffer[(nl + 1)...])
            guard let obj = try? JSONSerialization.jsonObject(with: line) as? [String: Any],
                  obj["type"] as? String == "info" else { continue }
            apply(obj)
        }
    }

    private func apply(_ o: [String: Any]) {
        let title = (o["title"] as? String).flatMap { $0.isEmpty ? nil : $0 }
        let artist = (o["artist"] as? String) ?? ""
        var next = info
        if let title {
            next.title = title
            next.artist = artist
        } else {
            next = .nothing
        }
        if let art = o["artwork"] as? String {
            next.artwork = art.isEmpty ? nil : Data(base64Encoded: art).map(Artwork.init(data:))
        } else if title == nil {
            next.artwork = nil
        }

        clock.playing = (o["playing"] as? NSNumber)?.boolValue ?? false
        clock.duration = (o["duration"] as? NSNumber)?.doubleValue ?? 0
        clock.rate = (o["rate"] as? NSNumber)?.doubleValue ?? 0
        if let e = (o["elapsed"] as? NSNumber)?.doubleValue {
            clock.report(position: e, at: (o["timestamp"] as? NSNumber)?.doubleValue)
        }
        pid = pid_t((o["pid"] as? NSNumber)?.int32Value ?? 0)
        appName = o["app"] as? String

        let changed = next.title != info.title || next.artist != info.artist || (next.artwork == nil) != (info.artwork == nil)
            || (o["artwork"] as? String).map { !$0.isEmpty } == true
        info = next
        if changed { onChange?(info) }
    }
}
#endif
