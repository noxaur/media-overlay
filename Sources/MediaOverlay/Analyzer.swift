import Accelerate
import Foundation

/// Turns system audio into things a scribble can dance to: log-spaced bands, loudness, bass and a short waveform.
final class Analyzer {
    static let bandCount = 40
    static let waveCount = 192

    private let n = 2048
    private let log2n: vDSP_Length = 11
    private let setup: FFTSetup
    private let window: [Float]
    private let samples: UnsafeMutablePointer<Float>
    private var real: [Float]
    private var imag: [Float]
    private var mags: [Float]
    private var previous: [Float]

    private(set) var bands = [Float](repeating: 0, count: Analyzer.bandCount)
    private(set) var wave = [Float](repeating: 0, count: Analyzer.waveCount)
    private(set) var level: Float = 0
    private(set) var bass: Float = 0
    /// Spectral flux, spikes on transients. Decays quickly.
    private(set) var onset: Float = 0

    init() {
        setup = vDSP_create_fftsetup(log2n, FFTRadix(kFFTRadix2))!
        window = vDSP.window(ofType: Float.self, usingSequence: .hanningDenormalized, count: n, isHalfWindow: false)
        samples = .allocate(capacity: n)
        real = .init(repeating: 0, count: n / 2)
        imag = .init(repeating: 0, count: n / 2)
        mags = .init(repeating: 0, count: n / 2)
        previous = .init(repeating: 0, count: Analyzer.bandCount)
    }

    deinit {
        vDSP_destroy_fftsetup(setup)
        samples.deallocate()
    }

    func update(from source: SystemAudio, dt: Double) {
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

        var rms: Float = 0
        vDSP_rmsqv(samples, 1, &rms, vDSP_Length(n))

        var windowed = [Float](repeating: 0, count: n)
        vDSP_vmul(samples, 1, window, 1, &windowed, 1, vDSP_Length(n))
        real.withUnsafeMutableBufferPointer { rp in
            imag.withUnsafeMutableBufferPointer { ip in
                var split = DSPSplitComplex(realp: rp.baseAddress!, imagp: ip.baseAddress!)
                windowed.withUnsafeBytes { raw in
                    vDSP_ctoz(raw.bindMemory(to: DSPComplex.self).baseAddress!, 2, &split, 1, vDSP_Length(n / 2))
                }
                vDSP_fft_zrip(setup, &split, 1, log2n, FFTDirection(FFT_FORWARD))
                vDSP_zvabs(&split, 1, &mags, 1, vDSP_Length(n / 2))
            }
        }

        let sr = Float(source.sampleRate)
        let binHz = sr / Float(n)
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
            // Rough normalisation: full-scale sine ≈ n/2 after zrip (×2) and Hann (×0.5).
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
    func band(at x: Double) -> Float {
        let p = max(0, min(1, x)) * Double(Analyzer.bandCount - 1)
        let i = Int(p)
        let j = min(Analyzer.bandCount - 1, i + 1)
        let f = Float(p - Double(i))
        return bands[i] + (bands[j] - bands[i]) * f
    }

    func waveSample(at x: Double) -> Float {
        let p = max(0, min(1, x)) * Double(Analyzer.waveCount - 1)
        let i = Int(p)
        let j = min(Analyzer.waveCount - 1, i + 1)
        let f = Float(p - Double(i))
        return wave[i] + (wave[j] - wave[i]) * f
    }
}
