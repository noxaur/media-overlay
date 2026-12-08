import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// A critically-dampable spring, stepped once per frame.
public struct Spring {
    public var x: Double
    public var v: Double = 0
    public init(x: Double) { self.x = x }
    public mutating func step(to target: Double, dt: Double, omega: Double, damping: Double = 1) {
        // Explicit steps go unstable once omega·dt gets large (a stiff spring on a slow frame): substep.
        let n = max(1, Int((omega * dt / 0.2).rounded(.up)))
        let h = dt / Double(n)
        for _ in 0..<n {
            let a = omega * omega * (target - x) - 2 * damping * omega * v
            v += a * h
            x += v * h
        }
    }
}

/// Small deterministic RNG for stable hand-drawn details.
public struct SplitMix {
    public var state: UInt64
    public init(seed: UInt64) { state = seed }
    public mutating func next() -> Double {
        state &+= 0x9E37_79B9_7F4A_7C15
        var z = state
        z = (z ^ (z >> 30)) &* 0xBF58_476D_1CE4_E5B9
        z = (z ^ (z >> 27)) &* 0x94D0_49BB_1331_11EB
        z ^= z >> 31
        return Double(z >> 11) / Double(1 << 53)
    }
}

public func smoothstep(_ a: Double, _ b: Double, _ x: Double) -> Double {
    let t = max(0, min(1, (x - a) / (b - a)))
    return t * t * (3 - 2 * t)
}

public func mix(_ a: SIMD3<Double>, _ b: SIMD3<Double>, _ t: Double) -> SIMD3<Double> { a + (b - a) * t }
public func mix(_ a: Double, _ b: Double, _ t: Double) -> Double { a + (b - a) * t }

// The simd module is Apple-only; these are the two pieces of it the core uses.
extension SIMD3 where Scalar == Double {
    public func dot(_ o: SIMD3<Double>) -> Double { (self * o).sum() }
    public var length: Double { dot(self).squareRoot() }
    public var normalized: SIMD3<Double> { self / length }
}

/// "3:07"
public func clock(_ s: Double) -> String {
    let v = max(0, Int(s.rounded(.down)))
    return String(format: "%d:%02d", v / 60, v % 60)
}
