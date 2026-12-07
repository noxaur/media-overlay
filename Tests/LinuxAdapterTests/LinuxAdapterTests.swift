import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
@testable import LinuxAdapter
import PlatformInterface
import Testing

@Suite struct DesktopDetectionTests {
    func detect(_ env: [String: String], omarchyPath: String? = nil, trayHost: Bool = false) -> LinuxDesktop {
        LinuxDesktop.detect(env: env.merging(["HOME": "/home/me"]) { a, _ in a }, trayHost: trayHost,
                            fileExists: { $0 == omarchyPath })
    }

    static let hyprland = ["XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "Hyprland", "HYPRLAND_INSTANCE_SIGNATURE": "x"]

    @Test func omarchy4() {
        // Omarchy 4 is a system package with OMARCHY_PATH set and its own Quickshell bar as the tray host.
        let d = detect(Self.hyprland.merging(["OMARCHY_PATH": "/usr/share/omarchy"]) { a, _ in a }, trayHost: true)
        #expect(d.shell == .hyprland && d.isOmarchy && d.session == .wayland)
        #expect(d.allowed.freePlacement)       // layer-shell
        #expect(d.allowed.statusArea)          // the bar's tray
        #expect(d.allowed.offscreenPlacement)  // Hyprland leaves layer surfaces past the monitor edge
        #expect(!d.allowed.globalClickMonitor)
        #expect(d.description == "Omarchy (Hyprland) on Wayland")
    }

    @Test func omarchyFromItsInstallPaths() {
        #expect(detect(Self.hyprland, omarchyPath: "/usr/share/omarchy").isOmarchy)
        #expect(detect(Self.hyprland, omarchyPath: "/home/me/.local/share/omarchy").isOmarchy)
        #expect(!detect(Self.hyprland).isOmarchy)
    }

    @Test func trayNeedsAHost() {
        // No StatusNotifierWatcher (a bar without a tray module): nowhere to live but the desktop.
        #expect(!detect(Self.hyprland).allowed.statusArea)
        #expect(detect(Self.hyprland, trayHost: true).allowed.statusArea)
    }

    @Test func gnomeWayland() {
        let d = detect(["XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "ubuntu:GNOME"])
        #expect(d.shell == .gnome)
        #expect(!d.allowed.freePlacement && !d.allowed.statusArea && !d.allowed.offscreenPlacement)
        #expect(d.allowed.mediaControl && d.allowed.systemAudio)
    }

    @Test func swayKeepsLayersOnScreen() {
        let d = detect(["XDG_SESSION_TYPE": "wayland", "XDG_CURRENT_DESKTOP": "sway", "SWAYSOCK": "/tmp/s"])
        #expect(d.allowed.freePlacement && !d.allowed.offscreenPlacement)
    }

    @Test func kdeX11() {
        let d = detect(["XDG_SESSION_TYPE": "x11", "DISPLAY": ":0", "XDG_CURRENT_DESKTOP": "KDE"], trayHost: true)
        #expect(d.session == .x11 && d.shell == .kde)
        #expect(d.allowed == .all)
    }

    @Test func noDisplay() {
        let d = detect([:])
        #expect(d.session == .unknown && d.shell == .unknown)
        #expect(!d.allowed.freePlacement && !d.allowed.clickThrough)
    }
}

/// The monitors on the machine this was built on: a 1.25× laptop-sized panel in the middle, one either side.
@Suite struct ScreenSpaceTests {
    static let json = """
    [{"id":0,"name":"HDMI-A-1","x":-1920,"y":80,"width":1920,"height":1200,"scale":1.00,"transform":0,"reserved":[0,26,0,0],"focused":false},
     {"id":1,"name":"DP-1","x":2048,"y":0,"width":1920,"height":1080,"scale":1.00,"transform":0,"reserved":[0,26,0,0],"focused":false},
     {"id":2,"name":"DP-2","x":0,"y":0,"width":2560,"height":1440,"scale":1.25,"transform":0,"reserved":[0,26,0,0],"focused":true}]
    """
    let space = ScreenSpace(monitors: HyprMonitor.parse(Data(json.utf8)))

    @Test func parsesHyprctlMonitors() {
        #expect(space.monitors.map(\.name) == ["HDMI-A-1", "DP-1", "DP-2"])
        // Hyprland gives physical pixels; the layout is in logical ones.
        #expect(space.monitors[2].logicalFrame == CGRect(x: 0, y: 0, width: 2048, height: 1152))
    }

    @Test func flipsToYUp() {
        // The lowest monitor bottom (HDMI-A-1, 80 + 1200) becomes y = 0.
        #expect(space.bottom == 1280)
        #expect(space.toCore(CGPoint(x: 10, y: 0)) == CGPoint(x: 10, y: 1280))
        #expect(space.fromCore(space.toCore(CGPoint(x: 5, y: 7))) == CGPoint(x: 5, y: 7))
    }

    @Test func barBecomesTheMenuBar() {
        let s = space.screens[2]
        #expect(s.frame == CGRect(x: 0, y: 128, width: 2048, height: 1152))
        #expect(s.visible == CGRect(x: 0, y: 128, width: 2048, height: 1126))
        #expect(s.barBottom == CGFloat(1280 - 26))
    }

    @Test func rotatedMonitorSwapsSides() {
        let m = HyprMonitor(name: "X", x: 0, y: 0, width: 1920, height: 1080, transform: 1)
        #expect(m.logicalFrame.size == CGSize(width: 1080, height: 1920))
    }

    @Test func tuckedRecordStaysOnItsMonitor() {
        // Tucked past DP-2's right edge, the centre is 128 px into DP-1: the surface stays on DP-2.
        #expect(space.monitor(for: CGPoint(x: 2176, y: 500), current: "DP-2")?.name == "DP-2")
        // Dragged well onto DP-1, it moves over.
        #expect(space.monitor(for: CGPoint(x: 2400, y: 500), current: "DP-2")?.name == "DP-1")
        // With no current monitor, the one under the centre.
        #expect(space.monitor(for: CGPoint(x: 2176, y: 500), current: nil)?.name == "DP-1")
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
        let m = MPRISMedia(following: false)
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

@Suite struct PlayerSelectionTests {
    func u(_ instance: String, _ playing: Bool, _ title: String = "Track") -> MPRISUpdate {
        MPRISUpdate(playing: playing, instance: instance, player: instance, title: title, artist: "", duration: 100, position: 0, artURL: "")
    }

    @Test func followsThePlayerYouHear() {
        // What this machine had: Spotify paused, an episode playing in mpv.
        var s = PlayerSelection()
        s.sync([u("spotify", false), u("tsukimi.mpv", true), u("chromium.instance1", false, "")])
        #expect(s.current == "tsukimi.mpv")
    }

    @Test func staysWhilePlayingThenMovesToTheNewest() {
        var s = PlayerSelection()
        s.update(u("spotify", true))
        s.update(u("mpv", false))
        #expect(s.current == "spotify")
        s.update(u("mpv", true))          // both playing: keep the one we were on
        #expect(s.current == "spotify")
        s.update(u("spotify", false))     // paused: the one still playing takes over
        #expect(s.current == "mpv")
    }

    @Test func keepsAPausedPlayerWhenNothingPlays() {
        var s = PlayerSelection()
        s.update(u("spotify", true))
        s.update(u("mpv", false))
        s.update(u("spotify", false))
        #expect(s.current == "spotify")   // so play resumes the same thing
    }

    @Test func dropsPlayersThatQuit() {
        var s = PlayerSelection()
        s.sync([u("spotify", false), u("mpv", true)])
        s.sync([u("spotify", false)])
        #expect(s.current == "spotify")
        s.sync([])
        #expect(s.current == nil && s.chosen == nil)
    }
}

@Suite struct RecordFramerTests {
    let s = MPRISUpdate.separator

    @Test func joinsATitleWithANewline() {
        var f = RecordFramer()
        let record = ["Playing", "spotify", "spotify", "Two\nLines", "Band", "1", "0", ""].joined(separator: s)
        let out = f.append(Data((record + "\n").utf8))
        #expect(out.count == 1)
        #expect(out.first??.contains("Two\nLines") == true)
        #expect(MPRISUpdate.parse(out[0]!)?.title == "Two\nLines")
    }

    @Test func emptyLineMeansAPlayerLeft() {
        var f = RecordFramer()
        let record = ["Paused", "mpv", "mpv", "Clip", "", "1", "0", ""].joined(separator: s)
        #expect(f.append(Data((record + "\n\n").utf8)).map { $0 == nil } == [false, true])
    }
}

@Suite struct MPRISClearTests {
    @Test func playerLeavingResetsTheClock() {
        let m = MPRISMedia(following: false)
        m.apply(MPRISUpdate(playing: true, instance: "x", player: "x", title: "T", artist: "", duration: 90, position: 42, artURL: ""))
        m.apply(nil)
        #expect(m.duration == 0 && m.elapsed == 0 && !m.isPlaying)
    }
}
