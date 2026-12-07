import Foundation
#if canImport(CoreGraphics)
import CoreGraphics
#endif
import PlatformInterface

/// Linux: MPRIS for media, the PipeWire/PulseAudio monitor for sound.
/// Windowing (a layer-shell or X11 overlay surface and a StatusNotifierItem tray icon) is not built yet,
/// so `capabilities` reports only what this adapter can do today, and `desktop.allowed` what the desktop would allow.
public final class LinuxPlatform: Platform {
    public let desktop: LinuxDesktop
    public let preferences: PreferenceStore = MemoryPreferences()
    private var timer: DispatchSourceTimer?

    public init(desktop: LinuxDesktop = .detect()) {
        self.desktop = desktop
    }

    /// Implemented so far: media and audio.
    public var implemented: PlatformCapabilities {
        var c = PlatformCapabilities.none
        c.mediaControl = which("playerctl") != nil
        c.systemAudio = MonitorAudio.candidates.contains { which($0.0) != nil }
        return c
    }

    public var capabilities: PlatformCapabilities {
        let a = desktop.allowed, i = implemented
        return PlatformCapabilities(mediaControl: a.mediaControl && i.mediaControl, systemAudio: a.systemAudio && i.systemAudio,
                                    freePlacement: a.freePlacement && i.freePlacement,
                                    offscreenPlacement: a.offscreenPlacement && i.offscreenPlacement,
                                    statusArea: a.statusArea && i.statusArea,
                                    globalClickMonitor: a.globalClickMonitor && i.globalClickMonitor,
                                    clickThrough: a.clickThrough && i.clickThrough)
    }

    public var displays: [Display] { [] }
    public var mouseLocation: CGPoint { .zero }

    public func makeMedia() -> MediaController { MPRISMedia() }
    public func makeAudio() -> AudioSource { MonitorAudio() }
    public func makeStatusItem() -> StatusAreaItem? { nil }
    public func monitorClicksElsewhere(_ handler: @escaping () -> Void) -> AnyObject? { nil }

    /// 60 Hz on the main queue.
    public func startFrameClock(_ tick: @escaping (Double) -> Void) {
        let t = DispatchSource.makeTimerSource(queue: .main)
        t.schedule(deadline: .now(), repeating: .milliseconds(16))
        let start = DispatchTime.now().uptimeNanoseconds
        t.setEventHandler { tick(Double(DispatchTime.now().uptimeNanoseconds - start) / 1e9) }
        t.resume()
        timer = t
    }

    public func quit() { exit(0) }
}
