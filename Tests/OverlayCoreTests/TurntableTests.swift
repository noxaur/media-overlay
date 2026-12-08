import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
@testable import OverlayCore
import PlatformInterface
import Testing

/// PROTOTYPE vinyl skin: hit testing has to land where the deck is drawn, on every side.
@Suite struct TurntableTests {
    @Test func localAndScreenRoundTrip() {
        for angle in [0, Double.pi / 2, .pi, -.pi / 2, 0.7] {
            let p = Turntable.local(Turntable.screen(along: 31, out: 112, angle: angle), angle: angle)
            #expect(abs(p.along - 31) < 1e-9 && abs(p.out - 112) < 1e-9)
        }
    }

    @Test func bodyOnTopSitsAboveTheRecord() {
        // Screen y is up: on top means positive y. The body hangs over the record's back edge, against the wall.
        let v = Turntable.screen(along: 0, out: Turntable.bodyMid, angle: .pi / 2)
        #expect(abs(v.dx) < 1e-9 && v.dy > 0)
        #expect(Turntable.bodyInner < Metrics.discDiameter / 2 && Turntable.bodyOuter > Metrics.discDiameter / 2)
        #expect(Turntable.hitsBody(v, angle: .pi / 2))
        #expect(!Turntable.hitsBody(v, angle: 0))
    }

    @Test func armIsGrabbableAtItsHeadshell() {
        let s = Turntable.stylus(progress: 0.4)
        #expect(Turntable.hitsArm(Turntable.screen(along: s, out: 0, angle: 0), angle: 0, stylus: s))
        #expect(!Turntable.hitsArm(.zero, angle: 0, stylus: s))
    }

    @Test func motorSitsClearOfThePlatter() {
        let d = hypot(Turntable.knobAlong, Turntable.knobOut)
        #expect(d - Turntable.knobRadius > Turntable.platterRadius)
        #expect(Turntable.hitsKnob(Turntable.screen(along: Turntable.knobAlong, out: Turntable.knobOut, angle: 0), angle: 0))
    }

    @Test func frontButtonsAreSeparateTargets() {
        for i in 0..<2 {
            let v = Turntable.screen(along: Turntable.buttonAlong(i), out: Turntable.bodyInner + 1.8 + Turntable.keyLift + Turntable.keyHeight / 2, angle: .pi / 2)
            #expect(Turntable.button(at: v, angle: .pi / 2) == i)
        }
        #expect(Turntable.button(at: Turntable.screen(along: 0, out: Turntable.bodyInner + 1.8 + Turntable.keyLift, angle: .pi / 2), angle: .pi / 2) == nil)
        // The parked carriage, in the slot below the keys, is still the arm's, not a key.
        #expect(Turntable.button(at: Turntable.screen(along: Turntable.carriageRest, out: Turntable.bodyInner, angle: .pi / 2), angle: .pi / 2) == nil)
    }

    @Test func dialSitsInsideItsPocket() {
        #expect(Turntable.dialOut - Turntable.dialRadius > Turntable.bodyInner)
        #expect(Turntable.dialOut + Turntable.dialRadius < Turntable.bodyOuter)
    }

    @Test func progressMapsAcrossTheGrooves() {
        #expect(abs(Turntable.progress(stylus: Turntable.stylus(progress: 0.25)) - 0.25) < 1e-9)
        #expect(Turntable.stylus(progress: 0) > Turntable.stylus(progress: 1))
    }
}
