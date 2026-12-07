#if os(Linux)
import Foundation
import LinuxAdapter
import OverlayCore
import PlatformInterface

/// Until the Linux presentation layer lands, the record plays in the terminal:
/// the shared core runs for real on MPRIS and the PipeWire monitor, and one status line shows its state.
///   media-overlay --capabilities   what this desktop allows and what is built
///   keys (then Enter): p play/pause, n next, b previous, f/r wind ±10 s, q quit
enum LinuxApp {
    static func main() {
        let platform = LinuxPlatform()
        if CommandLine.arguments.contains("--capabilities") {
            report(platform)
            exit(0)
        }
        report(platform)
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

    static func report(_ platform: LinuxPlatform) {
        print("Media Overlay on \(platform.desktop)\n")
        print("The desktop allows:\n\(indent(platform.desktop.allowed))\n")
        print("Working in this build:\n\(indent(platform.capabilities))\n")
        let policy = DockingPolicy(capabilities: platform.desktop.allowed)
        let docks = [("floating", Dock.free), ("tucked into an edge", .left), ("in the menu bar / tray", .menubar)]
            .filter { policy.allows($0.1) }.map(\.0)
        print("Homes the record can have here: \(docks.joined(separator: ", "))\n")
    }

    private static func indent(_ c: PlatformCapabilities) -> String {
        c.description.split(separator: "\n").map { "  " + $0 }.joined(separator: "\n")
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
