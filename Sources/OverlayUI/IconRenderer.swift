#if canImport(SwiftUI)
import AppKit
import OverlayCore
import PlatformInterface
import SwiftUI

/// `MediaOverlay --render-icon out.png` draws the app icon from the real disc views (used by scripts/bundle.sh).
public enum IconRenderer {
    @MainActor
    public static func render(to path: String) {
        let model = Model()
        model.info = TrackInfo(title: "", artist: "", artwork: nil)
        model.dark = false
        model.light = Lighting()
        model.discAngle = -0.35
        model.tiltX = Spring(x: 9)
        model.tiltY = Spring(x: -7)
        let D = Metrics.discDiameter
        let rx = model.tiltX.x * .pi / 180, ry = model.tiltY.x * .pi / 180
        let N = SIMD3(sin(ry), sin(rx), cos(rx) * cos(ry))
        let view = ZStack {
            Ellipse()
                .fill(Color.black.opacity(0.32))
                .frame(width: D * 0.92, height: D * 0.9)
                .blur(radius: 9)
                .offset(x: 4, y: 10)
            DiscBody(m: model, N: N)
                .frame(width: D, height: D)
                .rotation3DEffect(.radians(hypot(rx, ry)), axis: (x: rx, y: ry, z: 0), perspective: 0.45)
        }
        .frame(width: D * 1.22, height: D * 1.22)

        let renderer = ImageRenderer(content: view)
        renderer.scale = 1024 / (D * 1.22)
        renderer.isOpaque = false
        guard let cg = renderer.cgImage else { fatalError("icon render failed") }
        let rep = NSBitmapImageRep(cgImage: cg)
        try! rep.representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
    }
}
#endif

#if canImport(SwiftUI)
/// PROTOTYPE: `MediaOverlay --render-vinyl out.png [angleDegrees] [progress] [lift] [tiltX] [tiltY]` snapshots the vinyl deck.
public enum VinylSnapshot {
    @MainActor
    public static func render(to path: String, args: [String]) {
        let model = Model()
        model.info = TrackInfo(title: "", artist: "", artwork: nil)
        model.light = Lighting()
        model.discAngle = 0.4
        let deg = Double(args.first ?? "") ?? 90
        model.deckAngle = Spring(x: deg * .pi / 180)
        let progress = Double(args.dropFirst().first ?? "") ?? 0.3
        model.armTravel = Spring(x: Double(Turntable.stylus(progress: progress)))
        model.armLift = Spring(x: Double(args.dropFirst(2).first ?? "") ?? 0)
        model.dialTurn = Spring(x: 1)
        model.tiltX = Spring(x: Double(args.dropFirst(3).first ?? "") ?? 4)
        model.tiltY = Spring(x: Double(args.dropFirst(4).first ?? "") ?? -3)
        let rx = model.tiltX.x * .pi / 180, ry = model.tiltY.x * .pi / 180
        let N = SIMD3(sin(ry), sin(rx), cos(rx) * cos(ry))
        let S = VinylAssembly.size
        let view = ZStack {
            (ProcessInfo.processInfo.environment["MO_DARK"] != nil ? Color(white: 0.07) : Color(red: 0.86, green: 0.87, blue: 0.89))
            VinylAssembly(m: model, N: N, pump: 1)
                .rotation3DEffect(.radians(hypot(rx, ry)), axis: (x: rx, y: ry, z: 0), perspective: 0.45)
        }
        .frame(width: S, height: S)
        let renderer = ImageRenderer(content: view)
        renderer.scale = Double(ProcessInfo.processInfo.environment["MO_SCALE"] ?? "") ?? 3
        guard let cg = renderer.cgImage else { fatalError("render failed") }
        try! NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
    }
}
#endif
