import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface   // CGVector on Linux

/// The vinyl turntable, laid out like a wall-mounted linear-tracking deck.
/// The body hangs on the wall behind the record, over its back edge; the arm comes out of a slot in the
/// body's front face and leans down to the grooves; a belt runs from a motor puck beside the body round
/// the platter; a wire handle sticks out of the platter. Shared geometry for drawing and hit testing.
///
/// Positions are in the deck's own frame, centred on the record:
///   `out`   distance from the record's centre toward the wall the body hangs on,
///   `along` distance along the body (to the right when the body sits on top).
/// `angle` is where the body sits around the record, counter-clockwise in screen space (y up):
/// π/2 puts it on top, 0 on the right.
public enum Turntable {
    public static var r: CGFloat { Metrics.discDiameter / 2 }

    /// The teak body. Its back is against the wall just past the record's rim; its front overhangs the record.
    public static var bodyOuter: CGFloat { r + 3 }
    public static let bodyThickness: CGFloat = 22
    public static var bodyInner: CGFloat { bodyOuter - bodyThickness }
    /// How far the body stands up off the record; drawn as a block with parallax.
    public static let bodyHeight: CGFloat = 18
    public static var bodyStart: CGFloat { -r * 0.46 }
    public static var bodyEnd: CGFloat { r * 1.1 }
    public static let bodyCorner: CGFloat = 0.8
    public static var bodyMid: CGFloat { bodyInner + bodyThickness / 2 }

    /// Cross-section: a raised rail along the back that rolls down to a lower shelf in front,
    /// running the full length (the cut ends show that profile). Heights are fractions of `bodyHeight`.
    public static let railDepth: CGFloat = 6.5
    public static let endCap: CGFloat = 0
    public static let shelfHeight: CGFloat = 0.8
    public static let pocketFloorHeight: CGFloat = 0.7

    /// The slot in the body's front face that the carriage runs in.
    public static var slotOut: CGFloat { bodyInner }
    public static var slotStart: CGFloat { dialAlong + pocketHalfWidth + 4 }
    public static var slotEnd: CGFloat { bodyEnd - 6 }
    /// Where the carriage parks, against its stop.
    public static var carriageRest: CGFloat { rest + armLean }

    /// The carriage sits this far along from the stylus: the arm leans out of the slot toward the right.
    public static var armLean: CGFloat { -r * 0.42 }

    /// Stylus travel along the radius: outer groove to run-out, and the rest just past the platter.
    public static var grooveOuter: CGFloat { r * 0.955 }
    public static var grooveInner: CGFloat { r * 0.49 }
    public static var rest: CGFloat { r * 1.12 }
    /// Set down inside this the arm lands on the record; beyond it, on its rest. Halfway from the outer groove to the rim.
    public static var dropLimit: CGFloat { (grooveOuter + r) / 2 }
    public static var labelRadius: CGFloat { r * 0.41 }
    /// The smooth run-out between the last groove and the label.
    public static var runOut: CGFloat { r * 0.445 }

    /// The start dial, on the ledge at the body's left end.
    public static var dialAlong: CGFloat { bodyStart + 14 }
    public static var dialOut: CGFloat { bodyInner + pocketDepth - pocketHalfWidth }
    /// The dial sits in a U-shaped pocket cut down into the top, open to the front.
    public static var pocketHalfWidth: CGFloat { dialRadius + 2.6 }
    /// Deep enough for the big knob: the pocket runs on into the rail behind it.
    public static let pocketDepth: CGFloat = 19.2

    /// Previous and next: two small keys set into the shelf's front lip at the right end.
    public static func buttonAlong(_ i: Int) -> CGFloat { bodyEnd - endCap - 2.6 - keyWidth / 2 - (keyWidth + 2.4) * CGFloat(1 - i) }
    public static let keyWidth: CGFloat = 15
    public static let keyHeight: CGFloat = 8
    /// The keys sit on the raised shelf, so on screen they show about this far back from their footprint.
    static var keyLift: CGFloat { bodyHeight * 0.6 * shelfHeight }

    /// Which of the two front buttons is under the pointer (0 previous, 1 next).
    public static func button(at rel: CGVector, angle: Double) -> Int? {
        let p = local(rel, angle: angle)
        let near = bodyInner + 1.8 + keyLift
        guard p.out >= near - 2.5, p.out <= near + keyHeight + 2.5 else { return nil }
        return (0..<2).first { abs(p.along - buttonAlong($0)) <= keyWidth / 2 + 1 }
    }
    /// The volume knob.
    public static let dialRadius: CGFloat = 8
    /// The knob's top sits at shelf height, so on screen it shows this far back from its footprint.
    public static var dialLift: CGFloat { bodyHeight * 0.6 * shelfHeight }
    /// Its travel: from -135° (silent) to +135° (full), measured from straight back.
    public static let dialSweep: Double = 1.5 * .pi

    /// The motor puck beside the body's right end; the belt runs from it round the platter.
    public static var knobAlong: CGFloat { r * 1.2 }
    public static var knobOut: CGFloat { r * 0.47 }
    public static let knobRadius: CGFloat = 10.5
    /// A thin aluminium lip shows under the record's edge, more of it on the side the tilt reveals.
    public static var platterRadius: CGFloat { r + 1.2 }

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
        // The raised top shows further back than the footprint, so it counts too.
        return p.along >= bodyStart - 2 && p.along <= bodyEnd + 2 && p.out >= bodyInner - 2 && p.out <= bodyOuter + bodyHeight * 0.6 + 2
    }

    public static func hitsKnob(_ rel: CGVector, angle: Double) -> Bool {
        let p = local(rel, angle: angle)
        return hypot(p.along - knobAlong, p.out - knobOut) <= knobRadius + 3
    }

    /// The knob's angle (0 = pointing straight back, clockwise positive) under a pointer.
    public static func dialAngle(at rel: CGVector, angle: Double) -> Double {
        let p = local(rel, angle: angle)
        return atan2(Double(p.along - dialAlong), Double(p.out - dialOut - dialLift))
    }

    /// Within a few points of the knob's centre, where the pointer's angle round it is unreliable.
    public static func nearDialCentre(_ rel: CGVector, angle: Double) -> Bool {
        let p = local(rel, angle: angle)
        return hypot(p.along - dialAlong, p.out - dialOut - dialLift) < 3
    }

    public static func hitsDial(_ rel: CGVector, angle: Double) -> Bool {
        let p = local(rel, angle: angle)
        return hypot(p.along - dialAlong, p.out - dialOut - dialLift) <= dialRadius + 3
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
