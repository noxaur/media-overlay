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
        ("pw-record", ["-P", "stream.capture.sink=true", "--format=f32", "--rate=48000", "--channels=1", "-"]),
    ]

    public init() { start() }

    public func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int) {
        ring.latest(into: dst, count: count)
    }

    private func start() {
        for (name, args) in Self.candidates {
            guard let exe = which(name) else { continue }
            let ring = self.ring
            var leftover = Data()
            recorder = StreamingProcess(exe, args, onData: { d in
                // Samples can straddle reads; keep the odd bytes for next time.
                leftover.append(d)
                let whole = leftover.count / 4 * 4
                MonitorAudio.decode(leftover.prefix(whole), into: ring)
                leftover = Data(leftover.dropFirst(whole))
            }, onExit: { [weak self] in
                DispatchQueue.main.asyncAfter(deadline: .now() + 2) { self?.start() }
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
