import Foundation
@testable import LinuxAdapter
import PlatformInterface
import Testing

@Suite struct DesktopDetectionTests {
    func detect(_ env: [String: String], omarchyDir: Bool = false) -> LinuxDesktop {
        LinuxDesktop.detect(env: env.merging(["HOME": "/home/me"]) { a, _ in a },
                            fileExists: { omarchyDir && $0 == "/home/me/.local/share/omarchy" })
    }

    @Test func omarchy() {
        let d = detect(["XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "Hyprland", "HYPRLAND_INSTANCE_SIGNATURE": "x"], omarchyDir: true)
        #expect(d.shell == .hyprland && d.isOmarchy && d.session == .wayland)
        #expect(d.allowed.freePlacement)       // layer-shell
        #expect(d.allowed.statusArea)          // Waybar tray
        #expect(!d.allowed.offscreenPlacement) // layer surfaces stay on the output
        #expect(!d.allowed.globalClickMonitor)
        #expect(d.description == "Omarchy (Hyprland) on Wayland")
    }

    @Test func gnomeWayland() {
        let d = detect(["XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "ubuntu:GNOME"])
        #expect(d.shell == .gnome)
        #expect(!d.allowed.freePlacement && !d.allowed.statusArea)
        #expect(d.allowed.mediaControl && d.allowed.systemAudio)
    }

    @Test func kdeX11() {
        let d = detect(["XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XDG_CURRENT_DESKTOP": "KDE"])
        #expect(d.session == .x11 && d.shell == .kde)
        #expect(d.allowed == .all)
    }

    @Test func noDisplay() {
        let d = detect([:])
        #expect(d.session == .unknown && d.shell == .unknown)
        #expect(!d.allowed.freePlacement && !d.allowed.clickThrough)
    }
}

@Suite struct MPRISTests {
    @Test func parsesAPlayerctlLine() {
        let s = MPRISUpdate.separator
        let line = ["Playing", "spotify", "spotify", "Song", "Band", "215000000", "61500000", "https://i.scdn.co/x"].joined(separator: s)
        let u = MPRISUpdate.parse(line)
        #expect(u == MPRISUpdate(playing: true, instance: "spotify", player: "spotify", title: "Song", artist: "Band",
                                 duration: 215, position: 61.5, artURL: "https://i.scdn.co/x"))
        #expect(MPRISUpdate.parse("garbage") == nil)
    }

    @Test func formatHasEightFields() {
        #expect(MPRISUpdate.format.components(separatedBy: MPRISUpdate.separator).count == 8)
    }

    @Test func playerGoingAwayClearsTheTrack() {
        let m = MPRISMedia()
        var seen: [String] = []
        m.onChange = { seen.append($0.title) }
        m.apply(MPRISUpdate.parse(["Paused", "mpv", "mpv", "Clip", "", "10000000", "0", ""].joined(separator: MPRISUpdate.separator)))
        #expect(m.info.title == "Clip" && m.appName == "Mpv" && !m.isPlaying)
        m.apply(nil)
        #expect(seen == ["Clip", TrackInfo.nothing.title])
    }
}

@Suite struct MonitorAudioTests {
    @Test func decodesLittleEndianFloats() {
        let ring = SampleRing()
        var bytes = Data()
        for v: Float in [0.25, -0.5, 1] { withUnsafeBytes(of: v.bitPattern.littleEndian) { bytes.append(contentsOf: $0) } }
        MonitorAudio.decode(bytes, into: ring)
        var out = [Float](repeating: 0, count: 3)
        out.withUnsafeMutableBufferPointer { ring.latest(into: $0.baseAddress!, count: 3) }
        #expect(out == [0.25, -0.5, 1])
    }
}
