import Foundation
import PlatformInterface

/// Listens to the default output's monitor through PipeWire or PulseAudio, as raw mono float samples.
/// Tries `parec` (PulseAudio and pipewire-pulse) first, then `pw-record`.
public final class MonitorAudio: AudioSource {
    public let sampleRate: Double = 48_000
    private let ring = SampleRing()
    private var recorder: StreamingProcess?
    /// The command that is listening, for diagnostics.
    public private(set) var backend: String?

    static let candidates: [(String, [String])] = [
        ("parec", ["--device=@DEFAULT_MONITOR@", "--format=float32le", "--rate=48000", "--channels=1", "--latency-msec=20"]),
        ("pw-record", ["--raw", "-P", "stream.capture.sink=true", "--format=f32", "--rate=48000", "--channels=1", "-"]),
    ]

    public init() { start() }

    public func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int) {
        ring.latest(into: dst, count: count)
    }

    /// Which candidate to try first; moves on when one runs but never delivers audio.
    private var first = 0

    private func start() {
        let n = Self.candidates.count
        for k in 0..<n {
            let index = (first + k) % n
            let (name, args) = Self.candidates[index]
            guard let exe = which(name) else { continue }
            let ring = self.ring
            var leftover = Data()
            let heard = Flag()
            recorder = StreamingProcess(exe, args, onData: { d in
                heard.set()
                // Samples can straddle reads; keep the odd bytes for next time.
                leftover.append(d)
                let whole = leftover.count / 4 * 4
                MonitorAudio.decode(leftover.prefix(whole), into: ring)
                leftover = Data(leftover.dropFirst(whole))
            }, onExit: { [weak self] in
                guard let self else { return }
                if !heard.value { self.first = (index + 1) % n }
                DispatchQueue.main.asyncAfter(deadline: .now() + 2) { [weak self] in self?.start() }
            })
            if recorder != nil { backend = name; return }
        }
    }

    /// Little-endian float32 bytes into the ring.
    static func decode(_ bytes: Data, into ring: SampleRing) {
        bytes.withUnsafeBytes { raw in
            let n = raw.count / 4
            for i in 0..<n {
                let bits = UInt32(littleEndian: raw.loadUnaligned(fromByteOffset: i * 4, as: UInt32.self))
                ring.append(Float(bitPattern: bits))
            }
        }
    }
}

/// A flag set on the reader thread and read on the main queue.
final class Flag: @unchecked Sendable {
    private let lock = NSLock()
    private var on = false
    func set() { lock.lock(); on = true; lock.unlock() }
    var value: Bool { lock.lock(); defer { lock.unlock() }; return on }
}
