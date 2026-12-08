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
/// For design work: `MediaOverlay --render-vinyl out.png [angleDegrees] [progress] [lift] [tiltX] [tiltY]` snapshots the vinyl deck.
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
        model.pictureDisc = ProcessInfo.processInfo.environment["MO_PICTURE"] != nil
        model.outputLevel = 0.6
        if let art = ProcessInfo.processInfo.environment["MO_ART"], let data = FileManager.default.contents(atPath: art) {
            model.info = TrackInfo(title: "Test cover", artist: "Snapshot", artwork: Artwork(data: data))
        }
        model.knob = Spring(x: 0.6)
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

#if canImport(SwiftUI)
/// For design work: `MediaOverlay --render-vinyl-motion out.png` runs the real model through a cue sequence
/// (nothing → playing → paused → playing), prints how the arm's springs move, and writes a filmstrip.
public enum VinylMotionStrip {
    final class FakeMedia: MediaController {
        var info = TrackInfo.nothing
        var appName: String? { nil }
        var isPlaying = false
        var duration: Double = 200
        var elapsed: Double = 64
        var onChange: ((TrackInfo) -> Void)?
        func toggle() { isPlaying.toggle() }
        func next() {}
        func previous() {}
        func seek(to seconds: Double) { elapsed = seconds }
        func showApp() {}
    }

    @MainActor
    public static func render(to path: String) {
        let media = FakeMedia()
        let model = Model(media: media)
        model.light = Lighting()
        let dt = 1.0 / 60
        struct Frame { let t: Double; let travel: Double; let lift: Double; let dial: Double; let angle: Double; let label: String }
        var frames: [Frame] = []
        var maxLift = -1.0, minLift = 2.0
        var lastTravel = model.armTravel.x, reversals = 0, lastDir = 0.0
        for i in 0...300 {
            let t = Double(i) * dt
            if i == 15 { media.info = TrackInfo(title: "Song", artist: "Artist", artwork: nil); model.info = media.info; media.isPlaying = true }
            if i == 150 { media.isPlaying = false }
            if i == 225 { media.isPlaying = true }
            if media.isPlaying { media.elapsed += dt }
            model.tick(dt: dt, edgeLean: .zero, cursor: nil, pressPoint: nil)
            maxLift = max(maxLift, model.armLift.x); minLift = min(minLift, model.armLift.x)
            let d = model.armTravel.x - lastTravel
            if abs(d) > 1e-4 { let s = d > 0 ? 1.0 : -1.0; if lastDir != 0 && s != lastDir { reversals += 1 }; lastDir = s }
            lastTravel = model.armTravel.x
            if i % 15 == 0 {
                let state = i < 15 ? "no track" : i < 150 ? "play" : i < 225 ? "pause" : "play"
                frames.append(Frame(t: t, travel: model.armTravel.x, lift: model.armLift.x, dial: model.dialTurn.x, angle: model.discAngle,
                                    label: String(format: "%.2fs %@ lift %.2f", t, state, model.armLift.x)))
            }
        }
        print(String(format: "arm lift range %.3f…%.3f (outside 0…1 would be overshoot); travel direction reversals: %d", minLift, maxLift, reversals))

        let cell: CGFloat = 170
        let views = frames.map { f -> AnyView in
            let m = Model()
            m.info = TrackInfo(title: "Song", artist: "Artist", artwork: nil)
            m.light = Lighting()
            m.armTravel = Spring(x: f.travel); m.armLift = Spring(x: f.lift); m.dialTurn = Spring(x: f.dial); m.discAngle = f.angle
            let N = SIMD3<Double>(0, 0, 1)
            return AnyView(VStack(spacing: 2) {
                VinylAssembly(m: m, N: N, pump: 1)
                    .frame(width: VinylAssembly.size, height: VinylAssembly.size)
                    .offset(x: -40, y: 60)
                    .frame(width: cell, height: cell)
                    .clipped()
                Text(f.label).font(.system(size: 8, weight: .medium).monospacedDigit()).foregroundStyle(.black.opacity(0.7))
            })
        }
        let cols = 7
        let grid = VStack(spacing: 6) {
            ForEach(0..<((views.count + cols - 1) / cols), id: \.self) { r in
                HStack(spacing: 6) {
                    ForEach(0..<cols, id: \.self) { c in
                        let k = r * cols + c
                        if k < views.count { views[k] } else { Color.clear.frame(width: cell) }
                    }
                }
            }
        }
        .padding(8)
        .background(Color(red: 0.86, green: 0.87, blue: 0.89))
        let renderer = ImageRenderer(content: grid)
        renderer.scale = 2
        guard let cg = renderer.cgImage else { fatalError("render failed") }
        try! NSBitmapImageRep(cgImage: cg).representation(using: .png, properties: [:])!.write(to: URL(fileURLWithPath: path))
    }
}
#endif
