import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// PROTOTYPE (feat/vinyl-cd-player): the vinyl skin, a compact wooden linear-tracking deck attached
/// to one side of the record. Shared geometry for drawing and hit testing.
///
/// Positions are in the deck's own frame, centred on the record:
///   `out`   distance from the record's centre toward the deck body,
///   `along` distance along the body (to the right when the body sits on top).
/// `angle` is where the body sits around the record, counter-clockwise in screen space (y up):
/// π/2 puts it on top, 0 on the right.
public enum Turntable {
    static var r: CGFloat { Metrics.discDiameter / 2 }

    /// The wooden body. Its inner edge clears the record, so the body can hang off screen on its own.
    public static var bodyInner: CGFloat { r + 5 }
    public static let bodyThickness: CGFloat = 24
    /// How tall the body stands off the desk; drawn as a block with parallax.
    public static let bodyHeight: CGFloat = 13
    public static let bodyStart: CGFloat = 4
    public static let bodyEnd: CGFloat = 124
    public static let bodyCorner: CGFloat = 2
    public static var bodyOuter: CGFloat { bodyInner + bodyThickness }
    public static var bodyMid: CGFloat { bodyInner + bodyThickness / 2 }

    /// The slot the arm's carriage runs in, near the record side of the body.
    public static var slotOut: CGFloat { bodyInner + 7 }
    public static let slotStart: CGFloat = 48
    public static let slotEnd: CGFloat = 118

    /// The carriage sits this far along from the stylus: the arm leans across the record.
    public static let armLean: CGFloat = 14

    /// Stylus travel along the radius under the body: outer groove to run-out, and the rest past the rim.
    public static var grooveOuter: CGFloat { r * 0.955 }
    public static var grooveInner: CGFloat { r * 0.49 }
    public static var rest: CGFloat { r + 13 }
    public static var labelRadius: CGFloat { r * 0.41 }

    /// The start/stop dial on the body's top face.
    public static let dialAlong: CGFloat = 17
    public static var dialOut: CGFloat { bodyMid }
    public static let dialRadius: CGFloat = 6.5

    /// Stylus position for a point in the song (0...1).
    public static func stylus(progress: Double) -> CGFloat {
        grooveOuter + (grooveInner - grooveOuter) * CGFloat(max(0, min(1, progress)))
    }

    public static func progress(stylus a: CGFloat) -> Double {
        Double((a - grooveOuter) / (grooveInner - grooveOuter))
    }

    /// Screen offset (y up) from the record's centre for a point in the deck frame.
    public static func screen(along a: CGFloat, out o: CGFloat, angle: Double) -> CGVector {
        let u = CGVector(dx: cos(angle), dy: sin(angle))       // toward the body
        let v = CGVector(dx: sin(angle), dy: -cos(angle))      // along the body
        return CGVector(dx: u.dx * o + v.dx * a, dy: u.dy * o + v.dy * a)
    }

    /// The deck frame point under a screen offset (y up) from the record's centre.
    public static func local(_ rel: CGVector, angle: Double) -> (along: CGFloat, out: CGFloat) {
        let o = rel.dx * cos(angle) + rel.dy * sin(angle)
        let a = rel.dx * sin(angle) - rel.dy * cos(angle)
        return (a, o)
    }

    public static func hitsBody(_ rel: CGVector, angle: Double) -> Bool {
        let p = local(rel, angle: angle)
        return p.along >= bodyStart - 2 && p.along <= bodyEnd + 2 && p.out >= bodyInner - 2 && p.out <= bodyOuter + 2
    }

    public static func hitsDial(_ rel: CGVector, angle: Double) -> Bool {
        let p = local(rel, angle: angle)
        return hypot(p.along - dialAlong, p.out - dialOut) <= dialRadius + 4
    }

    /// On the arm or its headshell, with the stylus at `stylus`.
    public static func hitsArm(_ rel: CGVector, angle: Double, stylus: CGFloat) -> Bool {
        let p = local(rel, angle: angle)
        let a0 = stylus + armLean, o0 = slotOut     // carriage
        let a1 = stylus, o1: CGFloat = 0            // stylus
        let dx = a1 - a0, dy = o1 - o0
        let t = max(0, min(1, ((p.along - a0) * dx + (p.out - o0) * dy) / (dx * dx + dy * dy)))
        let d = hypot(p.along - (a0 + dx * t), p.out - (o0 + dy * t))
        return d < (t > 0.8 ? 11 : 7)
    }
}
