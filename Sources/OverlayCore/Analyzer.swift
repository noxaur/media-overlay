import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

/// Turns system audio into things a scribble can dance to: log-spaced bands, loudness, bass and a short waveform.
/// Pure Swift (no Accelerate), so it runs the same on every platform.
public final class Analyzer {
    public static let bandCount = 40
    public static let waveCount = 192

    static let n = 2048
    private let fft = FFT(size: Analyzer.n)
    private let window: [Float]
    private let samples: UnsafeMutablePointer<Float>
    private var windowed: [Float]
    private var mags: [Float]
    private var previous: [Float]

    public private(set) var bands = [Float](repeating: 0, count: Analyzer.bandCount)
    public private(set) var wave = [Float](repeating: 0, count: Analyzer.waveCount)
    public private(set) var level: Float = 0
    public private(set) var bass: Float = 0
    /// Spectral flux, spikes on transients. Decays quickly.
    public private(set) var onset: Float = 0

    public init() {
        let n = Analyzer.n
        // Hann, "denormalized" (periodic): 0.5 * (1 - cos(2πi/n)).
        window = (0..<n).map { Float(0.5 * (1 - cos(2 * Double.pi * Double($0) / Double(n)))) }
        samples = .allocate(capacity: n)
        samples.initialize(repeating: 0, count: n)
        windowed = .init(repeating: 0, count: n)
        mags = .init(repeating: 0, count: n / 2)
        previous = .init(repeating: 0, count: Analyzer.bandCount)
    }

    deinit { samples.deallocate() }

    public func update(from source: AudioSource, dt: Double) {
        let n = Analyzer.n
        source.latestSamples(into: samples, count: n)

        // Waveform: the most recent ~20 ms, lightly smoothed.
        let span = 960
        let start = n - span
        let step = span / Analyzer.waveCount
        for i in 0..<Analyzer.waveCount {
            var acc: Float = 0
            for k in 0..<step { acc += samples[start + i * step + k] }
            let v = acc / Float(step)
            wave[i] += (v - wave[i]) * 0.6
        }

        var sq: Float = 0
        for i in 0..<n {
            sq += samples[i] * samples[i]
            windowed[i] = samples[i] * window[i]
        }
        let rms = (sq / Float(n)).squareRoot()
        fft.magnitudes(of: windowed, into: &mags)

        let binHz = Float(source.sampleRate) / Float(n)
        let lo: Float = 35, hi: Float = 14_000
        let frameScale = Float(dt * 60)
        var flux: Float = 0
        for b in 0..<Analyzer.bandCount {
            let f0 = lo * pow(hi / lo, Float(b) / Float(Analyzer.bandCount))
            let f1 = lo * pow(hi / lo, Float(b + 1) / Float(Analyzer.bandCount))
            let i0 = max(1, Int(f0 / binHz))
            let i1 = max(i0 + 1, min(n / 2, Int(f1 / binHz)))
            var peak: Float = 0
            for i in i0..<i1 { peak = max(peak, mags[i]) }
            // Rough normalisation: a full-scale sine peaks at ≈ n/2 (FFT ×n/2, Hann ×0.5, then ×2 below).
            let db = 20 * log10(peak / Float(n / 2) + 1e-7)
            // Tilt so highs count about as much as lows.
            let tilt = Float(b) / Float(Analyzer.bandCount) * 14
            let v = max(0, min(1, (db + tilt + 62) / 54))
            let k: Float = v > bands[b] ? 0.55 : 0.10
            bands[b] += (v - bands[b]) * min(1, k * frameScale)
            flux += max(0, v - previous[b])
            previous[b] = v
        }

        let lv = max(0, min(1, rms * 3.2))
        level += (lv - level) * min(1, (lv > level ? 0.5 : 0.08) * frameScale)
        let b = (bands[0] + bands[1] + bands[2] + bands[3] + bands[4]) / 5
        bass += (b - bass) * min(1, (b > bass ? 0.6 : 0.12) * frameScale)
        let o = min(1, flux / 4)
        onset = max(o, onset - Float(dt) * 4)
    }

    /// Smoothly interpolated band value, x in 0...1.
    public func band(at x: Double) -> Float {
        let p = max(0, min(1, x)) * Double(Analyzer.bandCount - 1)
        let i = Int(p)
        let j = min(Analyzer.bandCount - 1, i + 1)
        let f = Float(p - Double(i))
        return bands[i] + (bands[j] - bands[i]) * f
    }

    public func waveSample(at x: Double) -> Float {
        let p = max(0, min(1, x)) * Double(Analyzer.waveCount - 1)
        let i = Int(p)
        let j = min(Analyzer.waveCount - 1, i + 1)
        let f = Float(p - Double(i))
        return wave[i] + (wave[j] - wave[i]) * f
    }
}

/// Iterative radix-2 FFT of a real signal. Magnitudes come out scaled ×2, matching vDSP_fft_zrip,
/// so the band normalisation reads the same as it did on Accelerate.
final class FFT {
    let size: Int
    private let bits: Int
    private let cosT: [Float], sinT: [Float]
    private let reversed: [Int]
    private var re: [Float], im: [Float]

    init(size: Int) {
        precondition(size > 1 && size & (size - 1) == 0, "FFT size must be a power of two")
        self.size = size
        bits = size.trailingZeroBitCount
        cosT = (0..<size / 2).map { Float(cos(2 * Double.pi * Double($0) / Double(size))) }
        sinT = (0..<size / 2).map { Float(-sin(2 * Double.pi * Double($0) / Double(size))) }
        let b = size.trailingZeroBitCount
        reversed = (0..<size).map { i in
            var r = 0, x = i
            for _ in 0..<b { r = (r << 1) | (x & 1); x >>= 1 }
            return r
        }
        re = .init(repeating: 0, count: size)
        im = .init(repeating: 0, count: size)
    }

    /// |X[k]| × 2 for k in 0..<size/2.
    func magnitudes(of input: [Float], into out: inout [Float]) {
        for i in 0..<size { re[reversed[i]] = input[i]; im[i] = 0 }
        var len = 2
        while len <= size {
            let half = len / 2, stride = size / len
            var start = 0
            while start < size {
                for k in 0..<half {
                    let wr = cosT[k * stride], wi = sinT[k * stride]
                    let a = start + k, b = a + half
                    let tr = re[b] * wr - im[b] * wi
                    let ti = re[b] * wi + im[b] * wr
                    re[b] = re[a] - tr; im[b] = im[a] - ti
                    re[a] += tr; im[a] += ti
                }
                start += len
            }
            len <<= 1
        }
        for k in 0..<size / 2 { out[k] = 2 * (re[k] * re[k] + im[k] * im[k]).squareRoot() }
    }
}
