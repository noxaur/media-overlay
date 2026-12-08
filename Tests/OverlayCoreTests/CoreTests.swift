import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
@testable import OverlayCore
import PlatformInterface
import Testing

@Suite struct FFTTests {
    @Test func matchesNaiveDFTScaledByTwo() {
        let n = 256
        // Spelled out: Swift 6.1 can't type-check it as one expression in time.
        let input: [Float] = (0..<n).map { i in
            let x = Double(i)
            let v: Double = sin(x * 0.37) + 0.5 * cos(x * 1.9) + 0.1 * Double(i % 7)
            return Float(v)
        }
        var out = [Float](repeating: 0, count: n / 2)
        FFT(size: n).magnitudes(of: input, into: &out)
        for k in 0..<n / 2 {
            var re = 0.0, im = 0.0
            for j in 0..<n {
                let a = -2 * Double.pi * Double(k * j) / Double(n)
                re += Double(input[j]) * cos(a); im += Double(input[j]) * sin(a)
            }
            #expect(abs(Double(out[k]) - 2 * (re * re + im * im).squareRoot()) < 1e-2, "bin \(k)")
        }
    }

    /// A full-scale sine lands in the top of the band range, silence at the bottom.
    @Test func analyzerHearsASine() {
        final class Sine: AudioSource {
            let sampleRate = 48_000.0
            func latestSamples(into dst: UnsafeMutablePointer<Float>, count: Int) {
                for i in 0..<count { dst[i] = Float(sin(2 * Double.pi * 1000 * Double(i) / sampleRate)) }
            }
        }
        let a = Analyzer()
        for _ in 0..<60 { a.update(from: Sine(), dt: 1.0 / 60) }
        let peak = a.bands.max() ?? 0
        #expect(peak > 0.9)
        #expect(a.level > 0.9)

        let quiet = Analyzer()
        for _ in 0..<60 { quiet.update(from: SilentAudio(), dt: 1.0 / 60) }
        #expect((quiet.bands.max() ?? 1) == 0)
    }
}

@Suite struct DockingPolicyTests {
    let screen = CGRect(x: 0, y: 0, width: 1440, height: 875)

    @Test func everythingAllowedWithFullCapabilities() {
        let p = DockingPolicy(capabilities: .all)
        #expect(p.allows(.free) && p.allows(.left) && p.allows(.right) && p.allows(.menubar))
    }

    @Test func plainWaylandOnlyFloats() {
        var caps = PlatformCapabilities.all
        caps.freePlacement = false
        caps.offscreenPlacement = false
        let p = DockingPolicy(capabilities: caps)
        #expect(p.allows(.free))
        #expect(!p.allows(.left) && !p.allows(.menubar))
        // A throw at the edge stays on screen instead of tucking.
        #expect(p.landing(projected: CGPoint(x: 2000, y: 400), visibleFrame: screen) == .free(CGPoint(x: 1440 - 84 - 24, y: 400)))
        #expect(!p.inMenubarZone(CGPoint(x: 100, y: 900), menuBarBottom: 875))
    }

    @Test func throwsTuckIntoTheNearestEdge() {
        let p = DockingPolicy(capabilities: .all)
        #expect(p.landing(projected: CGPoint(x: 1420, y: 300), visibleFrame: screen) == .edge(.right, y: 300))
        #expect(p.landing(projected: CGPoint(x: 10, y: 300), visibleFrame: screen) == .edge(.left, y: 300))
        #expect(p.landing(projected: CGPoint(x: 700, y: 300), visibleFrame: screen) == .free(CGPoint(x: 700, y: 300)))
    }

    @Test func tuckedRecordHangsPastTheEdge() {
        let p = DockingPolicy(capabilities: .all)
        let c = p.tuckedCenter(side: .right, y: 2000, visibleFrame: screen)
        #expect(c.x == 1440 + p.hideDistance)
        #expect(c.y == 875 - TabLayout.height / 2 - 12)
    }

    @Test func menubarZoneIsJustUnderTheBar() {
        let p = DockingPolicy(capabilities: .all)
        #expect(p.inMenubarZone(CGPoint(x: 500, y: 860), menuBarBottom: 875))
        #expect(!p.inMenubarZone(CGPoint(x: 500, y: 700), menuBarBottom: 875))
        #expect(!p.inMenubarZone(CGPoint(x: 500, y: 860), menuBarBottom: nil))
    }
}

@Suite struct PlaybackTests {
    final class FakeMedia: MediaController {
        var info = TrackInfo.nothing
        var appName: String? = "Fake"
        var isPlaying = true
        var duration: Double = 200
        var elapsed: Double = 50
        var onChange: ((TrackInfo) -> Void)?
        var seeks: [Double] = []
        var toggles = 0
        func toggle() { toggles += 1 }
        func next() {}
        func previous() {}
        func seek(to seconds: Double) { seeks.append(seconds) }
        func showApp() {}
    }

    @Test func handOnTheRecordWindsTheTrack() {
        let media = FakeMedia()
        let deck = Deck(media: media)
        deck.grab()
        deck.turn(by: 2 * .pi)          // one full turn forward
        deck.release()
        #expect(media.seeks.last == 50 + Deck.secondsPerTurn)
    }

    @Test func modelFollowsTrackChanges() {
        let media = FakeMedia()
        let model = Model(media: media)
        media.onChange?(TrackInfo(title: "Song", artist: "Band", artwork: nil))
        #expect(model.info.title == "Song")
        var ticks = 0
        model.onTick = { ticks += 1 }
        model.tick(dt: 1.0 / 60, edgeLean: .zero, cursor: nil, pressPoint: nil)
        #expect(ticks == 1)
        #expect(model.discAngle > 0)    // playing, so the record turns
    }

    @Test func stylusStaysInTheGrooveThroughAShortTrack() {
        let media = FakeMedia()
        media.duration = 15; media.elapsed = 0
        media.info = TrackInfo(title: "Short", artist: "Band", artwork: nil)
        let model = Model(media: media)
        model.vinyl = true
        model.armTravel.x = Double(Turntable.stylus(progress: 0)); model.armLift.x = 0     // already playing
        let dt = 1.0 / 60
        var highest = 0.0
        for i in 0..<Int(14 / dt) {
            media.elapsed = Double(i) * dt
            model.tick(dt: dt, edgeLean: .zero, cursor: nil, pressPoint: nil)
            highest = max(highest, model.armLift.x)
        }
        #expect(highest < 0.05)     // a fast glide isn't a jump: the arm stays down
    }

    @Test func clockExtrapolatesWhilePlaying() {
        var c = PlaybackClock()
        c.duration = 100
        c.report(position: 10, at: Date().timeIntervalSince1970 - 2)
        #expect(c.elapsed == 10)
        c.playing = true
        #expect(abs(c.elapsed - 12) < 0.1)
        #expect(c.clampSeek(500) == 99.5)
    }

    @Test func tabHitTesting() {
        #expect(TabLayout.item(atY: 0) == .play)
        #expect(TabLayout.item(atY: -58) == .disc)
        #expect(TabLayout.item(atY: 45) == nil)
    }
}

#if canImport(Accelerate)
import Accelerate

/// The analyzer used vDSP_fft_zrip before it went portable; the bands must read the same.
@Suite struct MatchesAccelerate {
    @Test func magnitudesMatchZrip() {
        let n = 2048, log2n = vDSP_Length(11)
        let input: [Float] = (0..<n).map { i in
            let x = Double(i)
            let v: Double = sin(x * 0.11) * 0.7 + sin(x * 0.9) * 0.2
            return Float(v)
        }
        var mine = [Float](repeating: 0, count: n / 2)
        FFT(size: n).magnitudes(of: input, into: &mine)

        let setup = vDSP_create_fftsetup(log2n, FFTRadix(kFFTRadix2))!
        defer { vDSP_destroy_fftsetup(setup) }
        var real = [Float](repeating: 0, count: n / 2), imag = [Float](repeating: 0, count: n / 2)
        var theirs = [Float](repeating: 0, count: n / 2)
        real.withUnsafeMutableBufferPointer { rp in
            imag.withUnsafeMutableBufferPointer { ip in
                var split = DSPSplitComplex(realp: rp.baseAddress!, imagp: ip.baseAddress!)
                input.withUnsafeBytes { raw in
                    vDSP_ctoz(raw.bindMemory(to: DSPComplex.self).baseAddress!, 2, &split, 1, vDSP_Length(n / 2))
                }
                vDSP_fft_zrip(setup, &split, 1, log2n, FFTDirection(FFT_FORWARD))
                vDSP_zvabs(&split, 1, &theirs, 1, vDSP_Length(n / 2))
            }
        }
        // Bin 0 holds DC and Nyquist packed together in zrip; the analyzer never reads it.
        for k in 1..<n / 2 {
            #expect(abs(mine[k] - theirs[k]) <= max(0.02, theirs[k] * 1e-3), "bin \(k)")
        }
    }
}
#endif

@Suite struct FeatureFlagTests {
    let mac = FeatureFlag("macOnly", title: "Mac", platforms: [.macOS], default: true)
    let both = FeatureFlag("both", title: "Both", default: false)
    let linux = FeatureFlag("linuxOnly", title: "Linux", platforms: [.linux], default: true)

    @Test func platformSpecificFlagsAreOffElsewhere() {
        let store = MemoryPreferences()
        let onMac = FeatureFlags(store: store, platform: .macOS, flags: [mac, both, linux])
        #expect(onMac.isOn(mac))
        #expect(!onMac.isOn(linux))
        #expect(onMac.available.map(\.id) == ["both", "macOnly"])   // agnostic first
        #expect(onMac.elsewhere.map(\.id) == ["linuxOnly"])
        onMac.set(linux, false)
        #expect(store.value("flag.linuxOnly") == nil)

        let onLinux = FeatureFlags(store: store, platform: .linux, flags: [mac, both, linux])
        #expect(onLinux.isOn(linux))
        #expect(!onLinux.isOn(mac))
    }

    @Test func onlyChangesAreStoredAndResetForgetsThem() {
        let store = MemoryPreferences()
        let flags = FeatureFlags(store: store, platform: .linux, flags: [both])
        var calls = 0
        let token = flags.observe { calls += 1 }
        flags.set(both, false)                       // already the default
        #expect(calls == 0 && store.value("flag.both") == nil)
        flags.toggle(both)
        #expect(flags.isOn(both) && flags.isChanged(both) && store.value("flag.both") == true)
        flags.resetAll()
        #expect(!flags.isOn(both) && !flags.anyChanged && store.value("flag.both") == nil)
        #expect(calls == 2)
        withExtendedLifetime(token) {}
    }

    @Test func environmentOverridesLastOneRunAndAreNotSaved() {
        let store = MemoryPreferences()
        let run = FeatureFlags(store: store, platform: .linux, flags: [both], environment: ["MO_FLAG_both": "1"])
        #expect(run.isOn(both))
        #expect(store.value("flag.both") == nil)
        #expect(run.isLocked(both))
        run.toggle(both)
        run.resetAll()
        #expect(run.isOn(both) && !run.isChanged(both))
        #expect(store.value("flag.both") == nil)
        #expect(!FeatureFlags(store: store, platform: .linux, flags: [both], environment: [:]).isOn(both))
    }
}
