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
