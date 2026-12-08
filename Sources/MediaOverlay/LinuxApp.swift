#if os(Linux)
import Foundation
import LinuxAdapter
import OverlayCairo
import OverlayCore
import PlatformInterface

/// The Linux composition root: the shared core on MPRIS and the PipeWire monitor, drawn with Cairo
/// in a layer-shell overlay, with a tray icon. Without a display (or layer-shell) it falls back to the terminal.
///   media-overlay                  the floating record
///   media-overlay --capabilities   what this desktop allows and what works
///   media-overlay --terminal       now playing + spectrum in the terminal; p, n, b, f, r, q then Enter
enum LinuxApp {
    static func main() {
        let args = CommandLine.arguments
        let gui = !args.contains("--terminal") && GtkRuntime.start()
        let platform = LinuxPlatform()
        if args.contains("--capabilities") {
            report(platform)
            exit(0)
        }
        guard gui else {
            if !args.contains("--terminal") { print("No Wayland or X11 display with layer-shell here, so the record plays in the terminal.\n") }
            runInTerminal(platform)
        }
        runOverlay(platform)
    }

    // MARK: overlay

    static func runOverlay(_ platform: LinuxPlatform) -> Never {
        let model = Model(media: platform.makeMedia(), audio: platform.makeAudio())
        model.flags = FeatureFlags(store: platform.preferences)
        let scene = CairoScene(model: model)
        guard let surface = LayerSurface(platform: platform,
                                         size: CGSize(width: Metrics.windowWidth, height: Metrics.windowHeight),
                                         draw: { cr, w, h in scene.draw(cr, width: w, height: h) }) else {
            print("This session has no wlr-layer-shell, so the record plays in the terminal.\n")
            runInTerminal(platform)
        }
        platform.discHitRadius = Double(Metrics.discDiameter / 2) * 1.18
        platform.renderTrayIcon = { cr, size in TrayIcon.draw(model, cr, size: size) }
        platform.trayTooltip = {
            let info = model.info
            let player = model.deck.media.appName.map { " · \($0)" } ?? ""
            return (info.title, (info.artist.isEmpty ? "" : info.artist) + player)
        }
        model.onTick = { [unowned surface] in surface.redraw() }
        // Turning the flag off only stops the rule being added: one already added stays until Hyprland reloads.
        var rulesApplied = false
        func applyRules() {
            guard !rulesApplied, model.flags.isOn(.hyprlandRules) else { return }
            rulesApplied = true
            for line in platform.applyHyprlandRules() where ProcessInfo.processInfo.environment["MO_DEBUG"] != nil {
                FileHandle.standardError.write("layerrule \(line)\n".data(using: .utf8)!)
            }
        }
        applyRules()
        let watch = model.flags.observe { applyRules() }
        let controller = OverlayController(model: model, platform: platform, surface: surface)
        withExtendedLifetime((controller, watch)) { GtkRuntime.run() }
    }

    // MARK: capabilities

    static func report(_ platform: LinuxPlatform) {
        print("Media Overlay on \(platform.desktop)\n")
        print("The desktop allows:\n\(indent(platform.desktop.allowed))\n")
        print("Working in this build:\n\(indent(platform.capabilities))\n")
        let policy = DockingPolicy(capabilities: platform.capabilities)
        let docks = [("floating", Dock.free), ("tucked into an edge", .left), ("in the tray", .menubar)]
            .filter { policy.allows($0.1) }.map(\.0)
        print("Homes the record can have here: \(docks.joined(separator: ", "))")
        if let h = platform.hyprland {
            print("\nHyprland IPC: \(h.socketPath)")
            for s in platform.screenSpace.screens {
                let m = s.monitor
                print("  \(m.name)\(m.focused ? " (focused)" : ""): \(Int(m.logicalFrame.width))×\(Int(m.logicalFrame.height)) at \(Int(m.x)),\(Int(m.y)), scale \(m.scale), bar \(Int(m.insets.top)) px")
            }
        }
    }

    private static func indent(_ c: PlatformCapabilities) -> String {
        c.description.split(separator: "\n").map { "  " + $0 }.joined(separator: "\n")
    }

    // MARK: terminal

    static func runInTerminal(_ platform: LinuxPlatform) -> Never {
        report(platform)
        print("")
        let model = Model(media: platform.makeMedia(), audio: platform.makeAudio())
        var last: Double = 0
        platform.startFrameClock { t in
            let dt = last == 0 ? 1.0 / 60 : t - last
            last = t
            model.tick(dt: dt, edgeLean: .zero, cursor: nil, pressPoint: nil)
            if Int(t * 60) % 4 == 0 { draw(model) }
        }
        readCommands(model)
        dispatchMain()
    }

    private static func draw(_ m: Model) {
        let deck = m.deck
        let title = [m.info.title, m.info.artist].filter { !$0.isEmpty }.joined(separator: " — ")
        let bars = " ▁▂▃▄▅▆▇█"
        let meter = (0..<16).map { i -> Character in
            let v = Double(m.analyzer.band(at: Double(i) / 15))
            return bars[bars.index(bars.startIndex, offsetBy: min(8, max(0, Int(v * 8.99))))]
        }
        let spinner = ["◐", "◓", "◑", "◒"][Int(m.discAngle / (.pi / 2)) & 3]
        let time = deck.duration > 0 ? "\(clock(deck.position)) / \(clock(deck.duration))" : clock(deck.position)
        let line = "\(spinner) \(deck.isPlaying ? "▶" : "❚❚") \(title.prefix(48))  \(time)  \(String(meter))"
        FileHandle.standardOutput.write(("\r\u{1B}[2K" + line).data(using: .utf8)!)
    }

    private static func readCommands(_ m: Model) {
        DispatchQueue.global().async {
            while let line = readLine() {
                DispatchQueue.main.async {
                    switch line.trimmingCharacters(in: .whitespaces) {
                    case "p", "": m.deck.togglePlay()
                    case "n": m.deck.next()
                    case "b": m.deck.previous()
                    case "f": m.deck.seek(by: 10)
                    case "r": m.deck.seek(by: -10)
                    case "q": exit(0)
                    default: break
                    }
                }
            }
        }
    }
}
#endif
