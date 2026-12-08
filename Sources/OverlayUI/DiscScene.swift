#if canImport(SwiftUI)
import AppKit
import OverlayCore
import PlatformInterface
import SwiftUI
import simd

/// The whole overlay: shadow on the desk, the tilted disc with its scribble halo, and the stash tab.
public struct DiscScene: View {
    @ObservedObject var m: Model

    public init(m: Model) { self.m = m }

    public var body: some View {
        let W = Metrics.windowWidth, Hh = Metrics.windowHeight
        let D = Metrics.discDiameter
        let r = Double(D) / 2
        let rx = m.tiltX.x * .pi / 180, ry = m.tiltY.x * .pi / 180
        let N = simd_normalize(SIMD3(sin(ry), sin(rx), cos(rx) * cos(ry)))
        let L = m.light.direction
        let lift = m.lift.x
        let pump = 1 + 0.018 * Double(m.analyzer.bass) + 0.01 * lift

        let scale = m.discScale
        // Shrinking into the menu bar: the scribble lets go first, then the record hands over to the icon.
        let haloFade = (1 - smoothstep(0.4, 0.75, m.menubar.x)) * max(0, min(1, m.scribble.x))
        let shadowFade = 1 - smoothstep(0.4, 0.75, m.menubar.x)
        let discFade = 1 - smoothstep(0.85, 1.0, m.menubar.x)

        ZStack {
            // Contact shadow on the desktop, thrown away from the light; longer when the sun is low.
            let reach = (16 + 7 * lift) / max(0.35, L.z) * (0.4 + 0.6 * m.light.intensity)
            let sx = max(-44, min(44, -L.x * reach)), sy = max(-44, min(44, L.y * reach))
            Ellipse()
                .fill(Color(red: 0.02, green: 0.03, blue: 0.08))
                .frame(width: D * 0.96, height: D * 0.93)
                .blur(radius: 12 + 5 * lift)
                .opacity((0.20 + 0.22 * m.light.intensity) * (1 - m.stash.x) * shadowFade)
                .offset(x: sx + m.bob.width * 0.4, y: sy - m.bob.height * 0.6 + 6)
                .scaleEffect(scale)

            if haloFade > 0.005 {
                ScribbleHalo(m: m, radius: r)
                    .frame(width: Hh, height: Hh)
                    .scaleEffect(pump)
                    .rotation3DEffect(.radians(hypot(rx, ry)), axis: (x: rx, y: ry, z: 0), perspective: 0.45)
                    .offset(m.bob)
                    .opacity((1 - smoothstep(0.55, 0.95, m.stash.x)) * haloFade)
                    .scaleEffect(scale)
            }

            Group {
                if m.vinyl {
                    VinylAssembly(m: m, N: N, pump: pump)
                } else {
                    DiscBody(m: m, N: N)
                        .frame(width: D, height: D)
                        .scaleEffect(pump)
                }
            }
                .rotation3DEffect(.radians(hypot(rx, ry)), axis: (x: rx, y: ry, z: 0), perspective: 0.45)
                .offset(m.bob)
                .opacity((1 - smoothstep(0.55, 0.95, m.stash.x)) * discFade)
                .scaleEffect(scale)

            StashTab(m: m)
                .opacity(smoothstep(0.6, 1.0, m.stash.x))
                .offset(x: m.tabSide == .right ? -(r + 48) : (r + 48))
        }
        .frame(width: W, height: Hh)
    }
}

// MARK: - Disc

struct DiscBody: View {
    @ObservedObject var m: Model
    let N: SIMD3<Double>

    var body: some View {
        let D = Metrics.discDiameter
        let r = Double(D) / 2
        let light = m.light
        let L = light.direction
        let H = simd_normalize(L + SIMD3(0, 0, 1))
        let diffuse = max(0, simd_dot(N, simd_normalize(SIMD3(L.x, L.y, max(L.z, 0.2)))))
        let brightness = min(1.0, max(0.80, light.ambient + 0.45 + light.intensity * diffuse * 0.5))
        let tint = mix(SIMD3(1, 1, 1), light.color, 0.11) * brightness
        let spec = pow(max(0, simd_dot(N, H)), 6) * light.intensity
        let lightAngle = atan2(-L.y, L.x)  // SwiftUI angle (y down) the light comes from
        let tiltPhase = (m.tiltX.x - m.tiltY.x) * 0.035

        ZStack {
            // Edge thickness: the rim side turned toward you peeks out behind the face.
            Circle()
                .fill(LinearGradient(colors: [Color(white: 0.72), Color(white: 0.42)], startPoint: .top, endPoint: .bottom))
                .offset(x: -N.x * 4, y: N.y * 4)
                .opacity(0.9)

            // Clear polycarbonate base.
            Circle().fill(RadialGradient(colors: [Color(white: 0.94, opacity: 0.55), Color(white: 0.80, opacity: 0.75)],
                                         center: .center, startRadius: 0, endRadius: r))

            // Metallised band between the hub and the print.
            Circle()
                .fill(AngularGradient(colors: [Color(white: 0.70), Color(white: 0.84), Color(white: 0.66), Color(white: 0.82), Color(white: 0.70)],
                                      center: .center, angle: .radians(lightAngle)))
                .frame(width: D * 0.285, height: D * 0.285)
                .mask(Ring(inner: 0.22 / 0.285).fill(style: FillStyle(eoFill: true)))
                .colorMultiply(rgb(tint))

            // Stacking ring and inner lip of the hub.
            Circle().strokeBorder(Color.white.opacity(0.35), lineWidth: 0.8).frame(width: D * 0.20, height: D * 0.20)
            Circle().strokeBorder(Color.black.opacity(0.07), lineWidth: 0.6).frame(width: D * 0.19, height: D * 0.19)
            Circle().strokeBorder(Color(white: 0.6).opacity(0.3), lineWidth: D * 0.015).frame(width: D * 0.21, height: D * 0.21)

            // The print, spinning with the record.
            ZStack {
                CoverArt(info: m.info)
                LabelPrint(info: m.info, D: D)
            }
            .frame(width: D * 0.975, height: D * 0.975)
            .clipShape(Circle())
            .mask(Ring(inner: 0.27 / 0.975).fill(style: FillStyle(eoFill: true)))
            .rotationEffect(.radians(m.discAngle))
            .saturation(1.25)
            .contrast(1.08)
            .colorMultiply(rgb(tint))

            // Diffraction rainbow, aligned with the light; slides through hues as you tilt.
            Circle()
                .fill(AngularGradient(stops: rainbowStops(center: lightAngle, phase: tiltPhase, strength: 0.75 * light.intensity),
                                      center: .center))
                .mask(ZStack {
                    Ring(inner: 0.955).fill(style: FillStyle(eoFill: true))
                    Ring(inner: 0.22 / 0.285).fill(style: FillStyle(eoFill: true)).frame(width: D * 0.285, height: D * 0.285)
                    Circle().opacity(0.04)
                })
                .blendMode(.plusLighter)

            // Specular sheen: stays put while the record turns underneath.
            let off = CGSize(width: (H.x - N.x) * r * 2.2, height: -(H.y - N.y) * r * 2.2)
            Circle()
                .fill(RadialGradient(colors: [rgb(light.color).opacity(0.32 * spec), rgb(light.color).opacity(0.06 * spec), .clear],
                                     center: UnitPoint(x: 0.5 + off.width / Double(D), y: 0.5 + off.height / Double(D)),
                                     startRadius: 0, endRadius: r * 1.05))
                .blendMode(.screen)

            // Glossy glare band, drifting with the tilt.
            Circle()
                .fill(LinearGradient(stops: [
                    .init(color: .clear, location: 0),
                    .init(color: .white.opacity(0.06 * light.intensity), location: 0.47 + tiltPhase * 0.6),
                    .init(color: .white.opacity(0.02), location: 0.53 + tiltPhase * 0.6),
                    .init(color: .clear, location: 1),
                ], startPoint: UnitPoint(x: 0.5 + cos(lightAngle) * 0.5, y: 0.5 + sin(lightAngle) * 0.5),
                   endPoint: UnitPoint(x: 0.5 - cos(lightAngle) * 0.5, y: 0.5 - sin(lightAngle) * 0.5)))
                .blendMode(.screen)

            // Rim: a crisp lit edge toward the light, darker away from it.
            Circle()
                .strokeBorder(AngularGradient(stops: rimStops(center: lightAngle, color: rgb(light.color), strength: light.intensity),
                                              center: .center), lineWidth: 1.6)
            Circle().strokeBorder(Color.black.opacity(0.22), lineWidth: 0.6)
            Circle().strokeBorder(Color.white.opacity(0.3), lineWidth: 0.6).frame(width: D * 0.18, height: D * 0.18)
        }
        .compositingGroup()
        .mask(Ring(inner: 0.09).fill(style: FillStyle(eoFill: true)))
    }

    private func rainbowStops(center: Double, phase: Double, strength: Double) -> [Gradient.Stop] {
        let count = 96
        let width = 0.42
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            var best = 0.0, hue = 0.0
            for c in [center, center + .pi] {
                let d = remainder(a - c, 2 * .pi)
                let w = exp(-(d * d) / (2 * width * width))
                if w > best { best = w; hue = (d / width * 0.35 + 0.5 + phase).truncatingRemainder(dividingBy: 1) }
            }
            if hue < 0 { hue += 1 }
            return .init(color: Color(hue: hue, saturation: 0.75, brightness: 1).opacity(best * strength), location: Double(i) / Double(count))
        }
    }

    private func rimStops(center: Double, color: Color, strength: Double) -> [Gradient.Stop] {
        let count = 48
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let d = remainder(a - center, 2 * .pi)
            let w = exp(-(d * d) / 0.5)
            return .init(color: w > 0.08 ? color.opacity(0.95 * w * strength) : .black.opacity(0.18 * (1 - w)),
                         location: Double(i) / Double(count))
        }
    }
}

struct CoverArt: View {
    let info: TrackInfo
    /// The film grain on the default cover; too coarse at label size.
    var grain = true
    var body: some View {
        if let img = info.artwork?.image {
            Image(nsImage: img).resizable().scaledToFill()
        } else {
            // A warm, grainy default cover in the spirit of a film-score CD.
            ZStack {
                // A still frame of the sbrf shader: sunlit yellow and gold, a soft mauve fold, a violet corner.
                MeshGradient(width: 4, height: 4, points: [
                    [0, 0], [0.30, 0], [0.68, 0], [1, 0],
                    [0, 0.34], [0.30, 0.36], [0.62, 0.26], [1, 0.34],
                    [0, 0.66], [0.40, 0.70], [0.74, 0.58], [1, 0.70],
                    [0, 1], [0.34, 1], [0.70, 1], [1, 1],
                ], colors: [
                    hex(0x9F7EA0), hex(0xCFA575), hex(0xFDE604), hex(0xFCFC00),
                    hex(0xAF8B8E), hex(0xDDA844), hex(0xFCFC00), hex(0xFDE604),
                    hex(0xEEB94E), hex(0xFDD419), hex(0xFCC41B), hex(0x9F7EA0),
                    hex(0xCFA575), hex(0xEEB94E), hex(0x8F72A0), hex(0x4834F3),
                ], smoothsColors: true)
                if grain { GrainOverlay() }
            }
        }
    }
}

struct GrainOverlay: View {
    var body: some View {
        Canvas { ctx, size in
            var rng = SplitMix(seed: 42)
            for _ in 0..<2600 {
                let x = rng.next() * size.width, y = rng.next() * size.height
                let v = rng.next()
                ctx.fill(Path(CGRect(x: x, y: y, width: 1, height: 1)),
                         with: .color(v > 0.5 ? .white.opacity(0.05) : .black.opacity(0.05)))
            }
        }
        .allowsHitTesting(false)
    }
}

struct LabelPrint: View {
    let info: TrackInfo
    let D: CGFloat
    var body: some View {
        Text(info.title)
            .font(.system(size: D * 0.10, weight: .bold))
            .tracking(-D * 0.002)
            .lineLimit(1)
            .minimumScaleFactor(0.4)
            // White on a real cover, warm brown ink on the yellow default.
            .foregroundStyle(info.artwork == nil ? hex(0x5A3A12).opacity(0.6) : .white.opacity(0.62))
            .shadow(color: .black.opacity(info.artwork == nil ? 0 : 0.25), radius: 1, y: 0.5)
            .frame(width: D * 0.6)
            .offset(y: -D * 0.30)
    }
}

// MARK: - Scribble halo

/// Hand-drawn loops around the disc. Their radius is the music: spectrum mapped around the ring,
/// the raw waveform riding on the first stroke, loudness swelling the whole thing.
struct ScribbleHalo: View {
    @ObservedObject var m: Model
    let radius: Double

    var body: some View {
        Canvas { ctx, size in
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            let ink = m.dark ? Color(white: 0.93) : Color(white: 0.07)
            for k in 0..<2 {
                ctx.fill(stroke(k, center: c), with: .color(ink.opacity(k == 1 ? 0.75 : 1)))
            }
        }
    }

    private func stroke(_ k: Int, center c: CGPoint) -> Path {
        let a = m.analyzer
        let r = radius
        let t = m.t
        let kd = Double(k)
        let seed = kd * 1.7 + 0.3
        let boil = (t * 10).rounded(.down) / 10          // drawn-on-paper jitter, 10 fps
        let level = Double(a.level), onset = Double(a.onset)
        let dir: Double = k % 2 == 0 ? 1 : -1
        let start = seed * 2.3 + dir * t * (0.10 + 0.035 * kd) + 0.3 * sin(t * 0.37 + seed)
        let sweep = 2 * Double.pi * (0.98 + 0.12 * (0.5 + 0.5 * sin(t * 0.21 + seed * 3)))
        let base = r * (1.09 + 0.06 * kd) + r * 0.03 * Double(m.hoverAmount.x)
        let squashX = 1 + 0.03 * sin(seed * 5 + t * 0.2)
        let squashY = 1 - 0.025 * cos(seed * 3 + t * 0.17)
        let count = 280

        var pts = [CGPoint](repeating: .zero, count: count + 1)
        var widths = [Double](repeating: 0, count: count + 1)
        for i in 0...count {
            let u = Double(i) / Double(count)
            let th = start + sweep * u
            var rad = base
            rad += r * 0.020 * sin(2 * th + t * 0.5 + seed)
            rad += r * 0.013 * sin(3 * th - t * 0.37 + seed * 2)
            rad += r * 0.006 * sin(7 * th + boil * 2.7 + seed)
            rad += r * 0.035 * (u - 0.5)                  // spiral a little outward, like a pen going round twice

            // Spectrum around the ring, mirrored so lows sit on one side and highs wrap to meet.
            var p = ((th + t * 0.12) / (2 * .pi)).truncatingRemainder(dividingBy: 1)
            if p < 0 { p += 1 }
            let mirrored = abs(p * 2 - 1)
            let s = Double(a.band(at: pow(mirrored, 1.4)))
            rad += r * (0.13 + 0.03 * kd) * s * s * (0.75 + 0.25 * sin(th * 6 + t * 2.4 + seed))
            // Waveform on the first stroke, faded at its ends.
            if k == 0 {
                let env = sin(.pi * u)
                rad += r * 0.12 * Double(a.waveSample(at: u)) * env
            }
            rad += r * 0.05 * level + r * 0.02 * onset

            pts[i] = CGPoint(x: c.x + cos(th) * rad * squashX, y: c.y + sin(th) * rad * squashY)
            let taper = pow(max(0, sin(.pi * u)), 0.55)
            widths[i] = (0.9 + 0.9 * level + 0.4 * onset) * taper * (0.8 + 0.2 * sin(th * 3 + seed + boil))
        }

        var left = [CGPoint](), right = [CGPoint]()
        left.reserveCapacity(count + 1); right.reserveCapacity(count + 1)
        for i in 0...count {
            let a = pts[max(0, i - 1)], b = pts[min(count, i + 1)]
            var nx = -(b.y - a.y), ny = b.x - a.x
            let len = max(0.0001, hypot(nx, ny))
            nx /= len; ny /= len
            let w = widths[i] / 2
            left.append(CGPoint(x: pts[i].x + nx * w, y: pts[i].y + ny * w))
            right.append(CGPoint(x: pts[i].x - nx * w, y: pts[i].y - ny * w))
        }
        var path = Path()
        path.addLines(left)
        for q in right.reversed() { path.addLine(to: q) }
        path.closeSubpath()
        return path
    }
}

// MARK: - Stash tab

/// What's left on the screen edge when the disc is tucked away, like a stashed Picture in Picture window,
/// with just enough to run the music.
struct StashTab: View {
    @ObservedObject var m: Model

    var body: some View {
        let dark = m.dark
        let ink = dark ? Color.white : Color(white: 0.12)
        let right = m.tabSide == .right
        let inward: CGFloat = right ? -1 : 1
        // Centre of the on-screen strip relative to the tab's centre.
        let shift = inward * (TabLayout.width / 2 - TabLayout.visible / 2 - 4)
        let pressed = TabLayout.Item(rawValue: m.pressedButton ?? -1)
        let shape = RoundedRectangle(cornerRadius: TabLayout.corner, style: .continuous)

        ZStack {
            // Frosted and see-through: the desktop shows through the tab.
            shape.fill(.ultraThinMaterial)
            shape.fill(dark ? Color(red: 0.01, green: 0.01, blue: 0.02).opacity(0.38) : Color(red: 0.97, green: 0.973, blue: 0.98).opacity(0.38))

            shape.strokeBorder(dark ? Color(white: 1, opacity: 0.16) : Color(white: 0.12, opacity: 0.55), lineWidth: dark ? 1 : 2.5)


            Group {
                // The record itself, spinning, as a little icon.
                ZStack {
                    CoverArt(info: m.info)
                        .frame(width: 18, height: 18)
                        .clipShape(Circle())
                        .rotationEffect(.radians(m.discAngle))
                    Circle().strokeBorder(ink.opacity(0.25), lineWidth: 0.5)
                }
                .frame(width: 18, height: 18)
                .mask(Ring(inner: 0.22).fill(style: FillStyle(eoFill: true)))
                .scaleEffect(pressed == .disc ? 0.85 : 1)
                .offset(y: TabLayout.y(.disc))

                control("backward.fill", .back, ink, pressed)
                control(m.deck.isPlaying ? "pause.fill" : "play.fill", .play, ink, pressed)
                control("forward.fill", .forward, ink, pressed)

                // Elapsed time.
                Text(clock(m.deck.position))
                    .font(.system(size: 8.5, weight: .medium, design: .rounded).monospacedDigit())
                    .foregroundStyle(ink.opacity(0.6))
                    .fixedSize()
                    .offset(y: TabLayout.timeY)
            }
            .offset(x: shift)
        }
        .frame(width: TabLayout.width, height: TabLayout.height)
        .shadow(color: .black.opacity(dark ? 0 : 0.12), radius: 6)
    }

    private func control(_ symbol: String, _ item: TabLayout.Item, _ ink: Color, _ pressed: TabLayout.Item?) -> some View {
        Image(systemName: symbol)
            .font(.system(size: item == .play ? 11 : 9, weight: .semibold))
            .foregroundStyle(ink.opacity(item == .play ? 0.95 : 0.75))
            .contentTransition(.symbolEffect(.replace))
            .frame(width: 20, height: 20)
            .scaleEffect(pressed == item ? 0.8 : 1)
            .offset(y: TabLayout.y(item))
    }
}

// MARK: - Helpers

struct Ring: Shape {
    /// Inner radius as a fraction of the outer.
    var inner: Double
    func path(in rect: CGRect) -> Path {
        var p = Path()
        p.addEllipse(in: rect)
        let inset = rect.width * (1 - inner) / 2
        p.addEllipse(in: rect.insetBy(dx: inset, dy: rect.height * (1 - inner) / 2))
        _ = inset
        return p
    }
}

func rgb(_ v: SIMD3<Double>) -> Color { Color(red: v.x, green: v.y, blue: v.z) }


func hex(_ v: UInt32) -> Color {
    Color(red: Double((v >> 16) & 0xFF) / 255, green: Double((v >> 8) & 0xFF) / 255, blue: Double(v & 0xFF) / 255)
}

extension Artwork {
    /// Decoded once, then kept on the artwork.
    var image: NSImage? {
        if let cached = decoded as? NSImage { return cached }
        let img = NSImage(data: data)
        decoded = img
        return img
    }
}

/// The core model drives SwiftUI: `onTick` sends `objectWillChange` (wired up by the app).
extension Model: ObservableObject {}
#endif
