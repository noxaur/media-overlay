#if canImport(SwiftUI)
import CoreText
import OverlayCore
import SwiftUI

/// The pen the settings are drawn with: the scribble halo's graphite ink on sketchbook paper,
/// with the record's own highlighter yellow as the marker.
/// Outlines wobble a little, start and end don't quite meet, and each shape keeps its own seed
/// so it looks the same every time it's drawn, until something about it changes and it's drawn again.
enum Sketch {
    struct Palette {
        let paper: Color
        let ink: Color
        let faint: Color
        let marker: Color

        static func of(_ scheme: ColorScheme) -> Palette {
            scheme == .dark
                ? Palette(paper: hex(0x232427), ink: hex(0xE9EAE6), faint: hex(0xE9EAE6).opacity(0.5), marker: hex(0xF2D21C))
                : Palette(paper: hex(0xF3F4F1), ink: hex(0x222326), faint: hex(0x222326).opacity(0.5), marker: hex(0xF7D80A))
        }
    }

    // MARK: font

    /// Excalifont (SIL Open Font License), shipped next to the app. Falls back to the system font if missing.
    static func font(_ size: CGFloat) -> Font {
        registerFont
        return .custom("Excalifont-Regular", size: size)
    }

    private static let registerFont: Void = {
        let name = "Excalifont-Regular", ext = "woff2"
        let candidates = [
            Bundle.main.url(forResource: name, withExtension: ext),
            // `swift run`: straight from the sources.
            URL(fileURLWithPath: #filePath).deletingLastPathComponent().appendingPathComponent("Resources/\(name).\(ext)"),
        ]
        guard let url = candidates.compactMap({ $0 }).first(where: { FileManager.default.fileExists(atPath: $0.path) }) else { return }
        CTFontManagerRegisterFontsForURL(url as CFURL, .process, nil)
    }()

    // MARK: outlines

    /// A rounded rectangle traced by hand, as points along the line.
    static func outline(_ rect: CGRect, radius: CGFloat, seed: UInt64, wobble: CGFloat = 1.1) -> [CGPoint] {
        let r = min(radius, rect.width / 2, rect.height / 2)
        let w = rect.width - 2 * r, h = rect.height - 2 * r
        let arc = CGFloat.pi / 2 * r
        let perimeter = 2 * w + 2 * h + 4 * arc
        guard perimeter > 1 else { return [] }

        // Clockwise from the top-left corner's end, in screen coordinates (y down).
        func point(_ s: CGFloat) -> CGPoint {
            var s = s.truncatingRemainder(dividingBy: perimeter)
            if s < 0 { s += perimeter }
            let segments: [(CGFloat, (CGFloat) -> CGPoint)] = [
                (w, { CGPoint(x: rect.minX + r + $0, y: rect.minY) }),
                (arc, { corner(CGPoint(x: rect.maxX - r, y: rect.minY + r), -.pi / 2 + $0 / max(r, 0.01)) }),
                (h, { CGPoint(x: rect.maxX, y: rect.minY + r + $0) }),
                (arc, { corner(CGPoint(x: rect.maxX - r, y: rect.maxY - r), $0 / max(r, 0.01)) }),
                (w, { CGPoint(x: rect.maxX - r - $0, y: rect.maxY) }),
                (arc, { corner(CGPoint(x: rect.minX + r, y: rect.maxY - r), .pi / 2 + $0 / max(r, 0.01)) }),
                (h, { CGPoint(x: rect.minX, y: rect.maxY - r - $0) }),
                (arc, { corner(CGPoint(x: rect.minX + r, y: rect.minY + r), .pi + $0 / max(r, 0.01)) }),
            ]
            for (length, at) in segments {
                if s <= length { return at(s) }
                s -= length
            }
            return segments[0].1(0)
        }
        func corner(_ c: CGPoint, _ a: CGFloat) -> CGPoint { CGPoint(x: c.x + cos(a) * r, y: c.y + sin(a) * r) }

        var rng = SplitMix(seed: seed &* 0x2545_F491_4F6C_DD1D &+ 7)
        let start = CGFloat(rng.next()) * perimeter
        let overshoot = 0.02 + 0.03 * CGFloat(rng.next())
        let p1 = CGFloat(rng.next()) * 6.3, p2 = CGFloat(rng.next()) * 6.3
        let f1 = 2 * .pi / (90 + 60 * CGFloat(rng.next())), f2 = 2 * .pi / (31 + 20 * CGFloat(rng.next()))
        let drift = (CGFloat(rng.next()) - 0.5) * 2.4

        let count = max(28, Int(perimeter / 5))
        let total = perimeter * (1 + overshoot)
        let center = CGPoint(x: rect.midX, y: rect.midY)
        return (0...count).map { i in
            let u = CGFloat(i) / CGFloat(count)
            let s = start + total * u
            let p = point(s)
            // Push along the line from the middle: a steady hand, a little off.
            var dx = p.x - center.x, dy = p.y - center.y
            let len = max(0.001, hypot(dx, dy))
            dx /= len; dy /= len
            let off = wobble * (0.65 * sin(s * f1 + p1) + 0.35 * sin(s * f2 + p2)) + drift * pow(u, 3)
            return CGPoint(x: p.x + dx * off, y: p.y + dy * off)
        }
    }

    static func path(_ pts: [CGPoint]) -> Path {
        var p = Path()
        if let first = pts.first {
            p.move(to: first)
            p.addLines(pts)
        }
        return p
    }

    /// A pen line that's thin at both ends and fuller in the middle, like the halo's strokes.
    static func tapered(_ pts: [CGPoint], width: CGFloat) -> Path {
        guard pts.count > 2 else { return path(pts) }
        let n = pts.count - 1
        var left: [CGPoint] = [], right: [CGPoint] = []
        for i in 0...n {
            let a = pts[max(0, i - 1)], b = pts[min(n, i + 1)]
            var nx = -(b.y - a.y), ny = b.x - a.x
            let len = max(0.0001, hypot(nx, ny))
            nx /= len; ny /= len
            let u = CGFloat(i) / CGFloat(n)
            let half = width / 2 * pow(max(0, sin(.pi * u)), 0.5)
            left.append(CGPoint(x: pts[i].x + nx * half, y: pts[i].y + ny * half))
            right.append(CGPoint(x: pts[i].x - nx * half, y: pts[i].y - ny * half))
        }
        var p = Path()
        p.addLines(left)
        for q in right.reversed() { p.addLine(to: q) }
        p.closeSubpath()
        return p
    }
}

/// A box drawn twice over, the second pass lighter, the way a pen goes round a shape.
struct SketchBox: Shape {
    var radius: CGFloat
    var seed: UInt64
    var wobble: CGFloat = 1.1
    var passes = 2

    func path(in rect: CGRect) -> Path {
        var p = Sketch.path(Sketch.outline(rect, radius: radius, seed: seed, wobble: wobble))
        guard passes > 1 else { return p }
        p.addPath(Sketch.path(Sketch.outline(rect.insetBy(dx: 0.6, dy: 0.6), radius: radius, seed: seed &+ 101, wobble: wobble * 0.8)))
        return p
    }
}

/// Marker hatching, zig-zagging left to right. Animate `trim` to colour it in.
struct Hatch: Shape {
    var spacing: CGFloat = 4.2
    var seed: UInt64

    func path(in rect: CGRect) -> Path {
        var rng = SplitMix(seed: seed)
        var p = Path()
        let lean = rect.height * 0.55
        var x = rect.minX - lean
        p.move(to: CGPoint(x: x, y: rect.maxY + 1))
        var up = true
        while x < rect.maxX + lean {
            x += spacing * (0.8 + 0.4 * CGFloat(rng.next()))
            let y = up ? rect.minY - 1 : rect.maxY + 1
            p.addLine(to: CGPoint(x: x + (up ? lean : 0), y: y))
            up.toggle()
        }
        return p
    }
}

/// A short ink line under a heading.
struct Underline: Shape {
    var seed: UInt64

    func path(in rect: CGRect) -> Path {
        var rng = SplitMix(seed: seed)
        let lift = CGFloat(rng.next()) * 2
        let count = 40
        let pts = (0...count).map { i -> CGPoint in
            let u = CGFloat(i) / CGFloat(count)
            let y = rect.midY + sin(u * .pi * 1.3 + 0.4) * 1.6 - lift * u
            return CGPoint(x: rect.minX + rect.width * u, y: y)
        }
        return Sketch.tapered(pts, width: rect.height)
    }
}

/// A loop with an arrowhead: put it back how it was.
struct ResetGlyph: Shape {
    func path(in rect: CGRect) -> Path {
        let c = CGPoint(x: rect.midX, y: rect.midY)
        let r = min(rect.width, rect.height) / 2
        var p = Path()
        let from = -0.35 * CGFloat.pi, to = 1.25 * CGFloat.pi
        let n = 30
        for i in 0...n {
            let a = from + (to - from) * CGFloat(i) / CGFloat(n)
            let rr = r * (1 + 0.06 * sin(a * 2.3))
            let q = CGPoint(x: c.x + cos(a) * rr, y: c.y - sin(a) * rr)
            if i == 0 { p.move(to: q) } else { p.addLine(to: q) }
        }
        // Head at the start, pointing back along the loop.
        let tip = CGPoint(x: c.x + cos(from) * r, y: c.y - sin(from) * r)
        p.move(to: CGPoint(x: tip.x - r * 0.62, y: tip.y + r * 0.05))
        p.addLine(to: tip)
        p.addLine(to: CGPoint(x: tip.x - r * 0.08, y: tip.y - r * 0.62))
        return p
    }
}
#endif
