import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// Everything the computer plays, as mono samples, so the scribble can move with the music.
/// macOS: a Core Audio process tap. Linux: the PipeWire/PulseAudio monitor of the default output.
public protocol AudioSource: AnyObject {
    var sampleRate: Double { get }
    /// Copies the most recent `count` samples (mono) into `dst`.
    func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int)
}

/// A lock-free-enough ring of the latest mono samples: one writer (the audio thread), one reader (the frame loop).
/// A torn read only shows up as one frame of slightly wrong scribble, so there is no lock.
public final class SampleRing {
    public static let size = 8192
    private let buffer: UnsafeMutablePointer<Float>
    public private(set) var writeIndex = 0

    public init() {
        buffer = .allocate(capacity: SampleRing.size)
        buffer.initialize(repeating: 0, count: SampleRing.size)
    }

    deinit { buffer.deallocate() }

    @inline(__always) public func append(_ sample: Float) {
        buffer[writeIndex] = sample
        writeIndex = (writeIndex + 1) & (SampleRing.size - 1)
    }

    public func latest(into dst: UnsafeMutablePointer<Float>, count: Int) {
        let w = writeIndex
        for i in 0..<count {
            dst[i] = buffer[(w - count + i + SampleRing.size) & (SampleRing.size - 1)]
        }
    }
}

/// Silence: used when the platform can't listen, and for rendering the app icon.
public final class SilentAudio: AudioSource {
    public init() {}
    public var sampleRate: Double { 48_000 }
    public func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int) {
        dst.update(repeating: 0, count: count)
    }
}

/// The system's output volume, for a volume knob. Nil `level` when the output device has no volume control.
public protocol OutputVolume: AnyObject {
    /// 0…1.
    var level: Double? { get }
    func set(_ level: Double)
}
