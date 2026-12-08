#if canImport(SwiftUI)
import AppKit
import OverlayCore
import PlatformInterface
import SwiftUI
import simd

// PROTOTYPE (feat/vinyl-cd-player): the record as vinyl, on a compact teak linear-tracking deck
// attached to one of its sides. Geometry lives in `Turntable` so hit testing matches the drawing.

/// Record and deck together, in one frame centred on the record, so they tilt as one object.
struct VinylAssembly: View {
    @ObservedObject var m: Model
    let N: SIMD3<Double>
    let pump: Double

    static let size: CGFloat = 400

    var body: some View {
        let D = Metrics.discDiameter
        ZStack {
            // No bass pulse here: the record, platter and deck are one rigid machine (the scribble still pulses).
            VinylRecord(m: m, N: N)
                .frame(width: D, height: D)
            DeckLayer(m: m)
                .opacity(m.deckPresence.x)
        }
        .frame(width: Self.size, height: Self.size)
        .compositingGroup()
    }
}

// MARK: - Record

struct VinylRecord: View {
    @ObservedObject var m: Model
    let N: SIMD3<Double>

    var body: some View {
        let D = Metrics.discDiameter
        let r = Double(D) / 2
        let light = m.light
        let L = light.direction
        let lightAngle = atan2(-L.y, L.x)
        let tiltPhase = (m.tiltX.x - m.tiltY.x) * 0.012
        let labelD = Turntable.labelRadius * 2
        let tint = mix(SIMD3(1, 1, 1), light.color, 0.11) * min(1.0, max(0.8, light.ambient + 0.45 + light.intensity * 0.4))

        let albumSeed = (m.info.artist + "|" + m.info.title).utf8.reduce(UInt64(5381)) { ($0 << 5) &+ $0 &+ UInt64($1) }
        let H = simd_normalize(L + SIMD3(0, 0, 1))
        let spec = pow(max(0, simd_dot(N, H)), 6) * light.intensity
        let off = CGSize(width: (H.x - N.x) * r * 2.2, height: -(H.y - N.y) * r * 2.2)

        ZStack {
            // The platter: polished aluminium, a lip showing round the record, catching the light in two arcs.
            ZStack {
                Circle().fill(AngularGradient(stops: metalStops(center: lightAngle, strength: 0.4 + 0.6 * light.intensity), center: .center))
                Circle().strokeBorder(LinearGradient(colors: [.white.opacity(0.7), .black.opacity(0.5)],
                                                     startPoint: UnitPoint(x: 0.5 + cos(lightAngle) * 0.5, y: 0.5 + sin(lightAngle) * 0.5),
                                                     endPoint: UnitPoint(x: 0.5 - cos(lightAngle) * 0.5, y: 0.5 - sin(lightAngle) * 0.5)),
                                      lineWidth: 0.8)
                Circle().strokeBorder(Color.black.opacity(0.55), lineWidth: 0.5).padding(-0.4)
            }
            .colorMultiply(rgb(tint))
            .frame(width: Turntable.platterRadius * 2, height: Turntable.platterRadius * 2)
            .offset(x: -N.x * 3, y: N.y * 3)
            // The record's own shadow on the platter.
            Circle().stroke(Color.black.opacity(0.6), lineWidth: 1.6).blur(radius: 0.9).padding(-0.4)

            // Edge of the record, seen as you tilt it.
            Circle().fill(Color(white: 0.13)).offset(x: -N.x * 2.5, y: N.y * 2.5)

            // Black vinyl and its grooves; the grooves don't change as it turns, so they stay still.
            Circle().fill(RadialGradient(colors: [Color(white: 0.085), Color(white: 0.05)], center: .center, startRadius: 0, endRadius: r))
            Grooves(strong: false, seed: albumSeed)

            // The streak of light across the grooves, facing the light and (fainter) opposite it.
            Circle()
                .fill(AngularGradient(stops: sheenStops(center: lightAngle + tiltPhase, color: light.color, strength: 0.75 + 0.6 * light.intensity),
                                      center: .center))
                .mask(Grooves(strong: true, seed: albumSeed))
                .blendMode(.screen)
            Circle()
                .fill(AngularGradient(stops: sheenStops(center: lightAngle + tiltPhase, color: light.color, strength: 0.18 * light.intensity),
                                      center: .center))
                .blur(radius: 6)
                .mask(Circle())
                .blendMode(.screen)

            // The smooth run-out by the label: no grooves, so it mirrors the light in a tight glint.
            Circle()
                .fill(AngularGradient(stops: sheenStops(center: lightAngle + tiltPhase * 2, color: light.color, strength: 0.5 * light.intensity),
                                      center: .center))
                .mask(Ring(inner: Turntable.labelRadius / Turntable.runOut).fill(style: FillStyle(eoFill: true)))
                .frame(width: Turntable.runOut * 2, height: Turntable.runOut * 2)
                .blendMode(.screen)

            // Wet-looking gloss: a soft highlight that slides as the record tilts, like on the CD.
            Circle()
                .fill(RadialGradient(colors: [rgb(light.color).opacity(0.20 * spec), rgb(light.color).opacity(0.05 * spec), .clear],
                                     center: UnitPoint(x: 0.5 + off.width / Double(D), y: 0.5 + off.height / Double(D)),
                                     startRadius: 0, endRadius: r * 0.8))
                .blendMode(.screen)

            // The label, spinning with the record, and a few specks of dust that ride along.
            ZStack {
                PrintedLabel(info: m.info, diameter: labelD)
                    .colorMultiply(rgb(tint))
                Dust()
            }
            .frame(width: D, height: D)
            .rotationEffect(.radians(m.discAngle))
            // Paper sits a touch below the vinyl: a soft inner shadow round its edge, and a matte sheen.
            Circle()
                .strokeBorder(Color.black.opacity(0.5), lineWidth: 2.5)
                .blur(radius: 1.2)
                .frame(width: labelD, height: labelD)
                .clipShape(Circle())
            Circle()
                .fill(RadialGradient(colors: [.white.opacity(0.14 * light.intensity), .clear],
                                     center: UnitPoint(x: 0.5 + cos(lightAngle) * 0.3, y: 0.5 + sin(lightAngle) * 0.3),
                                     startRadius: 0, endRadius: labelD * 0.6))
                .frame(width: labelD, height: labelD)
                .blendMode(.screen)

            // The spindle, polished steel.
            Circle().fill(Color.black.opacity(0.55)).frame(width: 7.5, height: 7.5).blur(radius: 0.8)
                .offset(x: -cos(lightAngle) * 1.2, y: -sin(lightAngle) * 1.2 + 0.6)
            Circle()
                .fill(RadialGradient(colors: [Color(white: 1), Color(white: 0.7), Color(white: 0.32)],
                                     center: UnitPoint(x: 0.5 + cos(lightAngle) * 0.25, y: 0.5 + sin(lightAngle) * 0.25),
                                     startRadius: 0, endRadius: 3.6))
                .frame(width: 6.5, height: 6.5)
                .overlay(Circle().strokeBorder(Color.black.opacity(0.4), lineWidth: 0.4))

            // Rim: the raised bead at the record's edge, lit toward the light, with a dark crease inside it.
            Circle().strokeBorder(Color.black.opacity(0.6), lineWidth: 0.6).padding(1.6)
            Circle()
                .strokeBorder(AngularGradient(stops: rimStops(center: lightAngle, strength: light.intensity), center: .center), lineWidth: 1.6)
        }
        .compositingGroup()
    }

    /// Polished aluminium: bright arcs facing the light and opposite it, darker between.
    private func metalStops(center: Double, strength: Double) -> [Gradient.Stop] {
        let count = 72
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let near = remainder(a - center, 2 * .pi), far = remainder(a - center - .pi, 2 * .pi)
            let w = exp(-near * near / 0.12) + 0.65 * exp(-far * far / 0.12)
            let v = 0.42 + 0.55 * w * strength + 0.04 * sin(a * 9)
            return .init(color: Color(white: min(1, v)), location: Double(i) / Double(count))
        }
    }

    private func sheenStops(center: Double, color: SIMD3<Double>, strength: Double) -> [Gradient.Stop] {
        let count = 72
        let c = rgb(mix(SIMD3(1, 1, 1), color, 0.35))
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let near = remainder(a - center, 2 * .pi), far = remainder(a - center - .pi, 2 * .pi)
            let w = 0.72 * exp(-near * near / 0.13) + 0.20 * exp(-far * far / 0.10) + 0.10 * exp(-near * near / 1.0)
            return .init(color: c.opacity(min(1, w * strength)), location: Double(i) / Double(count))
        }
    }

    private func rimStops(center: Double, strength: Double) -> [Gradient.Stop] {
        let count = 48
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let d = remainder(a - center, 2 * .pi)
            let w = exp(-(d * d) / 0.6)
            return .init(color: w > 0.1 ? Color.white.opacity(min(1, 0.85 * w * strength + 0.1)) : Color(white: 0.22).opacity(0.9), location: Double(i) / Double(count))
        }
    }
}

/// Concentric grooves with the gaps between songs. `strong` draws them as a mask for the sheen.
/// Concentric grooves, laid out like a real side: a handful of songs, each its own width and loudness
/// (loud passages are cut wider and catch more light), with smooth gaps between them. The layout comes
/// from the album, so every record looks a little different. `strong` draws them as a mask for the sheen.
struct Grooves: View {
    let strong: Bool
    var seed: UInt64 = 7

    struct Band { let start: Double; let end: Double; let loud: Double; let swell: Double }

    /// Songs from the outer edge inward, as fractions of the radius.
    static func bands(seed: UInt64) -> [Band] {
        var rng = SplitMix(seed: seed &* 2654435761 &+ 17)
        let inner = Double(Turntable.runOut / Turntable.r) + 0.01, outer = 0.972
        let count = 4 + Int(rng.next() * 3)
        let weights = (0..<count).map { _ in 0.6 + rng.next() }
        let total = weights.reduce(0, +)
        var out: [Band] = []
        var edge = outer
        for w in weights {
            let width = (outer - inner) * w / total
            out.append(Band(start: edge - width + 0.008, end: edge, loud: 0.55 + 0.6 * rng.next(), swell: rng.next() * 6.28))
            edge -= width
        }
        return out
    }

    var body: some View {
        Canvas { ctx, size in
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            let r = Double(size.width) / 2
            var rng = SplitMix(seed: seed)
            for band in Grooves.bands(seed: seed) {
                var rad = band.start * r
                while rad < band.end * r {
                    // Loudness drifts within a song: quiet intro, louder chorus.
                    let u = (rad / r - band.start) / (band.end - band.start)
                    let loud = band.loud * (0.75 + 0.25 * sin(u * 9 + band.swell)) * (0.6 + 0.4 * min(1, u * 6))
                    let v = rng.next()
                    let ring = Path(ellipseIn: CGRect(x: c.x - rad, y: c.y - rad, width: rad * 2, height: rad * 2))
                    if strong {
                        ctx.stroke(ring, with: .color(.white.opacity(min(1, (0.25 + 0.6 * v) * (0.5 + loud)))), lineWidth: 0.32)
                    } else {
                        ctx.stroke(ring, with: .color(.white.opacity((0.009 + 0.02 * v) * (0.6 + loud))), lineWidth: 0.28)
                    }
                    rad += 0.7 + 0.45 * loud + 0.35 * rng.next()
                }
                // The gap before the next song: smooth, so it reads darker and glassier.
                let g = band.start * r - 0.9
                let gap = Path(ellipseIn: CGRect(x: c.x - g, y: c.y - g, width: g * 2, height: g * 2))
                ctx.stroke(gap, with: .color(strong ? .white.opacity(0.08) : .black.opacity(0.5)), lineWidth: 1.2)
            }
            // The smooth lead-in at the rim.
            let lead = Path(ellipseIn: CGRect(x: c.x - r * 0.985, y: c.y - r * 0.985, width: r * 1.97, height: r * 1.97))
            ctx.stroke(lead, with: .color(.white.opacity(strong ? 0.35 : 0.05)), lineWidth: 2)
        }
        .allowsHitTesting(false)
    }
}

/// The paper label, printed like a real one: the cover in the middle, a black ring round it with the
/// song, artist, speed and side set along the edge.
struct PrintedLabel: View {
    let info: TrackInfo
    let diameter: CGFloat

    var body: some View {
        let d = diameter
        let artD = d * 0.70
        ZStack {
            Circle().fill(hex(0x171717))
            CoverArt(info: info, grain: false)
                .frame(width: artD, height: artD)
                .clipShape(Circle())
                .saturation(1.08)
            Canvas { ctx, size in
                let c = CGPoint(x: size.width / 2, y: size.height / 2)
                let R = size.width / 2 * 0.86
                // Groups set tight, with the leftover space shared out evenly between them round the ring.
                let title = info.title.isEmpty ? "Media Overlay" : info.title
                let groups: [(String, Font.Weight)] = [(title, .semibold), (info.artist, .medium), ("33⅓ RPM", .regular), ("Side A", .regular)]
                    .filter { !$0.0.isEmpty }
                let ink = Color(red: 0.95, green: 0.92, blue: 0.86)
                let circ = 2 * .pi * R
                var fs: CGFloat = 3.4
                var set: [[(GraphicsContext.ResolvedText, CGFloat)]] = []
                var used: CGFloat = 0
                let tracking: CGFloat = 0.35
                for _ in 0..<8 {
                    set = groups.map { g in
                        g.0.uppercased().map { ch in
                            let t = ctx.resolve(Text(String(ch)).font(.system(size: fs, weight: g.1)).foregroundColor(ink))
                            return (t, t.measure(in: CGSize(width: 40, height: 40)).width + tracking)
                        }
                    }
                    used = set.flatMap { $0 }.reduce(0) { $0 + $1.1 }
                    if used < circ * 0.82 { break }
                    fs *= 0.9
                }
                let gap = (circ - used) / CGFloat(set.count)
                let dot = ctx.resolve(Text("·").font(.system(size: fs, weight: .bold)).foregroundColor(ink.opacity(0.6)))
                var a = -Double.pi / 2
                func place(_ t: GraphicsContext.ResolvedText, at mid: Double) {
                    var g = ctx
                    g.translateBy(x: c.x + R * cos(mid), y: c.y + R * sin(mid))
                    g.rotate(by: .radians(mid + .pi / 2))
                    g.draw(t, at: .zero, anchor: .center)
                }
                for word in set {
                    for (t, w) in word {
                        place(t, at: a + Double((w / 2) / R))
                        a += Double(w / R)
                    }
                    place(dot, at: a + Double((gap / 2) / R))
                    a += Double(gap / R)
                }
            }
        }
        .frame(width: d, height: d)
        .clipShape(Circle())
    }
}

/// A few specks on the record, so you can see it turn.
struct Dust: View {
    var body: some View {
        Canvas { ctx, size in
            var rng = SplitMix(seed: 19)
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            let r = Double(size.width) / 2
            for _ in 0..<14 {
                let a = rng.next() * 2 * .pi
                let d = r * (0.5 + 0.45 * rng.next())
                let s = 0.6 + rng.next() * 0.9
                ctx.fill(Path(ellipseIn: CGRect(x: c.x + cos(a) * d, y: c.y + sin(a) * d, width: s, height: s)),
                         with: .color(.white.opacity(0.10 + 0.14 * rng.next())))
            }
        }
        .allowsHitTesting(false)
    }
}

// MARK: - Deck

/// The teak body, its slot, the start dial, and the linear-tracking arm, drawn in the deck's own frame
/// (body on top, along = x) and turned to whichever side it's attached to.
struct DeckLayer: View {
    @ObservedObject var m: Model

    var body: some View {
        Canvas { ctx, size in
            let T = Turntable.self
            // Local frame: SwiftUI y down, body on top (toward the wall). Turn it to the deck's side.
            let rot = Double.pi / 2 - m.deckAngle.x
            ctx.translateBy(x: size.width / 2, y: size.height / 2)
            ctx.rotate(by: .radians(rot))

            let light = m.light
            let L = light.direction
            let la = atan2(-L.y, L.x) - rot                      // where the light comes from, in this frame
            let toLight = CGVector(dx: cos(la), dy: sin(la))
            let I = light.intensity

            // Parallax. Seen from in front of the deck, raised parts shift back toward the wall, so the body's
            // front face shows; tilting the record shifts them further, and the other walls come and go.
            let rx = m.tiltX.x * .pi / 180, ry = m.tiltY.x * .pi / 180
            let ts = CGVector(dx: 1.6 * sin(ry), dy: -1.6 * sin(rx))
            let lift = CGVector(dx: (ts.dx * cos(rot) + ts.dy * sin(rot)) * T.bodyHeight,
                                dy: min(-0.45, -ts.dx * sin(rot) + ts.dy * cos(rot) - 0.6) * T.bodyHeight)
            func up(_ p: CGPoint, _ h: CGFloat) -> CGPoint { CGPoint(x: p.x + lift.dx * h, y: p.y + lift.dy * h) }

            drawHandle(&ctx, toLight: toLight, la: la)
            drawMotor(&ctx, toLight: toLight, la: la, up: up)

            let base = CGRect(x: T.bodyStart, y: -T.bodyOuter, width: T.bodyEnd - T.bodyStart, height: T.bodyThickness)
            let top = base.offsetBy(dx: lift.dx, dy: lift.dy)

            // The body hangs above the record: its shadow falls across the record's back edge.
            ctx.drawLayer { l in
                l.addFilter(.blur(radius: 6))
                l.translateBy(x: -toLight.dx * 10, y: -toLight.dy * 10 + 4)
                l.fill(Path(roundedRect: base, cornerRadius: 3), with: .color(Color(red: 0.03, green: 0.02, blue: 0.02).opacity(0.36 + 0.25 * I)))
            }

            // The glossy record mirrors the teak hanging over it, fading as it leaves the body's edge.
            ctx.drawLayer { l in
                l.clip(to: Path(ellipseIn: CGRect(x: -T.r + 1.5, y: -T.r + 1.5, width: (T.r - 1.5) * 2, height: (T.r - 1.5) * 2)))
                l.addFilter(.blur(radius: 2.2))
                l.blendMode = .screen
                let y0 = -T.bodyInner, depth: CGFloat = 5
                l.fill(Path(CGRect(x: T.bodyStart + 2, y: y0, width: T.bodyEnd - T.bodyStart - 4, height: depth)),
                       with: .linearGradient(Gradient(colors: [hex(0xB8743E).opacity(0.09 + 0.05 * I), hex(0xB8743E).opacity(0)]),
                                             startPoint: CGPoint(x: 0, y: y0), endPoint: CGPoint(x: 0, y: y0 + depth)))
            }
            // Where the body overhangs the record, the gap under it is dark.
            ctx.drawLayer { l in
                l.clip(to: Path(ellipseIn: CGRect(x: -T.r, y: -T.r, width: T.r * 2, height: T.r * 2)))
                l.addFilter(.blur(radius: 1.6))
                l.fill(Path(CGRect(x: T.bodyStart, y: -T.bodyInner - 1, width: T.bodyEnd - T.bodyStart, height: 3)), with: .color(.black.opacity(0.75)))
            }

            // The walls you can see: those facing away from where the top has shifted.
            let corners = [CGPoint(x: base.minX, y: base.minY), CGPoint(x: base.maxX, y: base.minY),
                           CGPoint(x: base.maxX, y: base.maxY), CGPoint(x: base.minX, y: base.maxY)]
            for k in 0..<4 {
                let p0 = corners[k], p1 = corners[(k + 1) % 4]
                let n = CGVector(dx: p1.y - p0.y, dy: -(p1.x - p0.x))
                let nl = hypot(n.dx, n.dy)
                let nu = CGVector(dx: n.dx / nl, dy: n.dy / nl)
                guard nu.dx * lift.dx + nu.dy * lift.dy < -0.01 else { continue }
                var wall = Path()
                wall.addLines([p0, p1, up(p1, 1), up(p0, 1)])
                wall.closeSubpath()
                let lit = nu.dx * toLight.dx + nu.dy * toLight.dy
                ctx.fill(wall, with: .color(hex(0x8E4E24)))
                ctx.drawLayer { w in
                    w.clip(to: wall)
                    for g in WoodGrain.lines.prefix(16) {
                        w.stroke(g.path.offsetBy(dx: 0, dy: (p0.y + p1.y) / 2 + T.bodyMid), with: .color(hex(0x4E2810).opacity(g.alpha * 0.7)), lineWidth: g.width * 0.7)
                    }
                    w.fill(wall, with: .linearGradient(Gradient(colors: [.black.opacity(0.32), .black.opacity(0.04)]),
                                                       startPoint: p0, endPoint: up(p0, 1)))
                    w.fill(wall, with: .color(lit > 0 ? .white.opacity(0.14 * lit * I) : .black.opacity(-0.2 * lit)))
                }
                if abs(nu.dx) > 0.9 {
                    // The cut ends show end grain: growth rings arcing across, from a heart below the board.
                    ctx.drawLayer { w in
                        w.clip(to: wall)
                        let heart = CGPoint(x: (p0.x + p1.x) / 2 + lift.dx * 0.5, y: -T.bodyInner + 14 + lift.dy * 0.5)
                        var rng = SplitMix(seed: nu.dx > 0 ? 3 : 5)
                        var rr: CGFloat = 8
                        while rr < 40 {
                            w.stroke(Path(ellipseIn: CGRect(x: heart.x - rr * 0.35, y: heart.y - rr, width: rr * 0.7, height: rr * 2)),
                                     with: .color(hex(0x3E1E0A).opacity(0.18 + 0.14 * rng.next())), lineWidth: 0.35)
                            rr += 1.6 + 1.6 * CGFloat(rng.next())
                        }
                    }
                }
                ctx.stroke(wall, with: .color(hex(0x3A1E0C).opacity(0.5)), style: StrokeStyle(lineWidth: 0.5, lineJoin: .round))
                if nu.dy > 0.9 { drawFrontFace(&ctx, up: up, toLight: toLight, I: I) }
            }

            // The dial's pocket: its floor sits lower, the cut wall runs round behind the dial, then the top.
            let floorH: CGFloat = 0.6
            var floor = ctx
            floor.translateBy(x: lift.dx * floorH, y: lift.dy * floorH)
            drawTop(&floor, toLight: toLight, la: la, I: I, part: .ledge)
            let rim = DeckLayer.pocketRim()
            let dialC = CGPoint(x: T.dialAlong, y: -T.dialOut)
            // Contact shade where the floor meets the cut wall.
            ctx.drawLayer { l in
                l.translateBy(x: lift.dx * floorH, y: lift.dy * floorH)
                l.clip(to: DeckLayer.pocket())
                l.addFilter(.blur(radius: 1.3))
                l.stroke(rim, with: .color(.black.opacity(0.55)), lineWidth: 2.6)
            }
            // The cut wall, lit where it faces the light, shaded where it turns away.
            let la0 = atan2(toLight.dy, toLight.dx)
            let wallShade = Gradient(stops: [
                .init(color: hex(0xC08A5A), location: 0),
                .init(color: hex(0x7A4724), location: 0.25),
                .init(color: hex(0x4A2914), location: 0.5),
                .init(color: hex(0x7A4724), location: 0.75),
                .init(color: hex(0xC08A5A), location: 1),
            ])
            for i in 0...8 {
                let h = floorH + (1 - floorH) * CGFloat(i) / 8
                let c = CGPoint(x: dialC.x + lift.dx * h, y: dialC.y + lift.dy * h)
                // A wall's inward face looks back across the pocket, so it's lit when it stands opposite the light.
                ctx.stroke(rim.offsetBy(dx: lift.dx * h, dy: lift.dy * h),
                           with: .conicGradient(wallShade, center: c, angle: .radians(la0 + .pi)), lineWidth: 1.2)
            }
            var face = ctx
            face.translateBy(x: lift.dx, y: lift.dy)
            drawTop(&face, toLight: toLight, la: la, I: I, glint: -lift.dx * 5, part: .raised)

            drawArm(&ctx, toLight: toLight, la: la, up: up)
        }
        .allowsHitTesting(false)
    }

    /// The belt: from the motor's pulley round the platter's rim.
    private func drawBelt(_ ctx: inout GraphicsContext, pulley c2: CGPoint, pulleyRadius r2: CGFloat, toLight: CGVector) {
        let T = Turntable.self
        let c1 = CGPoint.zero, r1 = T.platterRadius + 0.6
        let d = hypot(c2.x - c1.x, c2.y - c1.y)
        let v = CGVector(dx: (c2.x - c1.x) / d, dy: (c2.y - c1.y) / d)
        let h = (r1 - r2) / d, q = (1 - h * h).squareRoot()
        var belt = Path()
        belt.addEllipse(in: CGRect(x: -r1, y: -r1, width: r1 * 2, height: r1 * 2))
        for sgn in [-1.0, 1.0] {
            let n = CGVector(dx: h * v.dx - sgn * q * v.dy, dy: h * v.dy + sgn * q * v.dx)
            belt.move(to: CGPoint(x: c1.x + n.dx * r1, y: c1.y + n.dy * r1))
            belt.addLine(to: CGPoint(x: c2.x + n.dx * r2, y: c2.y + n.dy * r2))
        }
        belt.addEllipse(in: CGRect(x: c2.x - r2, y: c2.y - r2, width: r2 * 2, height: r2 * 2))
        // Charcoal rubber with a faint lit edge.
        ctx.stroke(belt, with: .color(Color(white: 0.09)), lineWidth: 1.0)
        ctx.stroke(belt.offsetBy(dx: toLight.dx * 0.35, dy: toLight.dy * 0.35), with: .color(.white.opacity(0.12)), lineWidth: 0.3)
    }

    /// The wire carry handle sticking out of the platter on the left.
    private func drawHandle(_ ctx: inout GraphicsContext, toLight: CGVector, la: Double) {
        let R = Turntable.platterRadius
        let th = Double.pi * 1.1
        let u = CGVector(dx: cos(th), dy: sin(th)), side = CGVector(dx: -u.dy, dy: u.dx)
        let w: CGFloat = 7, reach: CGFloat = 15
        var loop = Path()
        let a = CGPoint(x: u.dx * (R - 2) + side.dx * w, y: u.dy * (R - 2) + side.dy * w)
        let b = CGPoint(x: u.dx * (R - 2) - side.dx * w, y: u.dy * (R - 2) - side.dy * w)
        loop.move(to: a)
        loop.addLine(to: CGPoint(x: a.x + u.dx * reach, y: a.y + u.dy * reach))
        loop.addLine(to: CGPoint(x: b.x + u.dx * reach, y: b.y + u.dy * reach))
        loop.addLine(to: b)
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 1.4))
            l.translateBy(x: -toLight.dx * 4, y: -toLight.dy * 4 + 2.5)
            l.stroke(loop, with: .color(.black.opacity(0.45)), style: StrokeStyle(lineWidth: 2.2, lineJoin: .round))
        }
        chrome(&ctx, loop, width: 2.6, toLight: toLight)
        // Black rubber grommets where the wire goes into the platter.
        for p in [a, b] {
            let g = Path(ellipseIn: CGRect(x: p.x - 2.1, y: p.y - 2.1, width: 4.2, height: 4.2))
            ctx.fill(g, with: .radialGradient(Gradient(colors: [Color(white: 0.22), Color(white: 0.05)]),
                                              center: CGPoint(x: p.x + toLight.dx, y: p.y + toLight.dy), startRadius: 0, endRadius: 2.6))
        }
    }

    /// The motor puck and the aluminium rod that holds it off the wall. Its mark spins with the motor.
    private func drawMotor(_ ctx: inout GraphicsContext, toLight: CGVector, la: Double, up: (CGPoint, CGFloat) -> CGPoint) {
        let T = Turntable.self
        let K = CGPoint(x: T.knobAlong, y: -T.knobOut)
        let kr = T.knobRadius
        let rodY = -(T.bodyOuter - 7)
        let hRod: CGFloat = 0.6, hKnob: CGFloat = 0.55

        // Rod along the wall from under the body to an end cap, and a strut down to the puck.
        var rod = Path()
        rod.move(to: up(CGPoint(x: T.bodyEnd - 6, y: rodY), hRod))
        rod.addLine(to: up(CGPoint(x: T.knobAlong + 14, y: rodY), hRod))
        var strut = Path()
        strut.move(to: up(CGPoint(x: K.x, y: rodY), hRod))
        strut.addLine(to: up(K, hKnob))
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 2))
            l.translateBy(x: -toLight.dx * 6, y: -toLight.dy * 6 + 3)
            l.stroke(rod, with: .color(.black.opacity(0.3)), lineWidth: 4)
            l.stroke(strut, with: .color(.black.opacity(0.3)), lineWidth: 4)
            l.fill(Path(ellipseIn: CGRect(x: K.x - kr, y: K.y - kr, width: kr * 2, height: kr * 2)), with: .color(.black.opacity(0.45)))
        }
        chrome(&ctx, rod, width: 4.2, toLight: toLight, cap: .butt)
        chrome(&ctx, strut, width: 3.6, toLight: toLight, cap: .butt)
        // A machined clamp where the strut meets the rod.
        let jc = up(CGPoint(x: K.x, y: rodY), hRod)
        let clamp = Path(roundedRect: CGRect(x: jc.x - 3.6, y: jc.y - 3.2, width: 7.2, height: 6.4), cornerRadius: 1)
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 1))
            l.fill(clamp.offsetBy(dx: -toLight.dx * 1.5, dy: -toLight.dy * 1.5 + 1), with: .color(.black.opacity(0.5)))
        }
        drawMetal(&ctx, clamp, la: la)
        ctx.fill(Path(ellipseIn: CGRect(x: jc.x - 0.9, y: jc.y - 0.9, width: 1.8, height: 1.8)), with: .color(Color(white: 0.2)))
        let capC = up(CGPoint(x: T.knobAlong + 16, y: rodY), hRod)
        let capP = Path(ellipseIn: CGRect(x: capC.x - 3.2, y: capC.y - 3.2, width: 6.4, height: 6.4))
        ctx.fill(capP, with: .radialGradient(Gradient(colors: [Color(white: 0.35), Color(white: 0.06)]),
                                             center: CGPoint(x: capC.x + toLight.dx * 1.5, y: capC.y + toLight.dy * 1.5), startRadius: 0, endRadius: 4))

        // The puck from the bottom up: a brushed silver shoulder, the pulley groove the belt rides in,
        // then the black cap. Stacked slices, so the parallax shows its sides.
        let steps = 12
        for i in 0...3 {
            let c = up(K, hKnob * CGFloat(i) / CGFloat(steps))
            let rr = kr * 0.8
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - rr, y: c.y - rr, width: rr * 2, height: rr * 2)),
                     with: .linearGradient(Gradient(colors: [Color(white: 0.85), Color(white: 0.45)]),
                                           startPoint: CGPoint(x: c.x + toLight.dx * rr, y: c.y + toLight.dy * rr),
                                           endPoint: CGPoint(x: c.x - toLight.dx * rr, y: c.y - toLight.dy * rr)))
        }
        let pulleyH = hKnob * 4.5 / CGFloat(steps)
        let pc = up(K, pulleyH), pr = kr * 0.6
        ctx.fill(Path(ellipseIn: CGRect(x: pc.x - pr, y: pc.y - pr, width: pr * 2, height: pr * 2)), with: .color(Color(white: 0.12)))
        drawBelt(&ctx, pulley: pc, pulleyRadius: pr + 0.4, toLight: toLight)
        for i in 6...steps {
            let c = up(K, hKnob * CGFloat(i) / CGFloat(steps))
            ctx.fill(Path(ellipseIn: CGRect(x: c.x - kr, y: c.y - kr, width: kr * 2, height: kr * 2)),
                     with: .color(Color(white: 0.06 + 0.03 * Double(i - 6) / Double(steps - 6))))
        }
        let topC = up(K, hKnob)
        let topDisc = Path(ellipseIn: CGRect(x: topC.x - kr, y: topC.y - kr, width: kr * 2, height: kr * 2))
        ctx.fill(topDisc, with: .radialGradient(Gradient(colors: [Color(white: 0.2), Color(white: 0.1)]),
                                                center: CGPoint(x: topC.x + toLight.dx * kr * 0.4, y: topC.y + toLight.dy * kr * 0.4),
                                                startRadius: 0, endRadius: kr * 1.2))
        // Spun finish: faint concentric rings with a bright streak toward the light.
        ctx.fill(topDisc, with: .conicGradient(Gradient(colors: [.white.opacity(0.0), .white.opacity(0.16), .white.opacity(0.0), .white.opacity(0.08), .white.opacity(0.0)]),
                                               center: topC, angle: .radians(la - .pi / 4)))
        for rr in stride(from: kr * 0.3, to: kr * 0.9, by: 1.4) {
            ctx.stroke(Path(ellipseIn: CGRect(x: topC.x - rr, y: topC.y - rr, width: rr * 2, height: rr * 2)), with: .color(.white.opacity(0.035)), lineWidth: 0.4)
        }
        // Knurled edge, turning with the motor.
        let spin = m.discAngle * 3
        for i in 0..<40 {
            let t = spin + Double(i) / 40 * 2 * .pi
            var k = Path()
            k.move(to: CGPoint(x: topC.x + cos(t) * (kr - 1.8), y: topC.y + sin(t) * (kr - 1.8)))
            k.addLine(to: CGPoint(x: topC.x + cos(t) * kr, y: topC.y + sin(t) * kr))
            let lit = cos(t - la)
            ctx.stroke(k, with: .color(.white.opacity(0.08 + 0.25 * max(0, lit))), lineWidth: 0.5)
        }
        ctx.stroke(topDisc, with: .color(.white.opacity(0.25)), lineWidth: 0.5)
        var mark = Path()
        mark.move(to: CGPoint(x: topC.x + cos(spin) * kr * 0.45, y: topC.y + sin(spin) * kr * 0.45))
        mark.addLine(to: CGPoint(x: topC.x + cos(spin) * kr * 0.85, y: topC.y + sin(spin) * kr * 0.85))
        ctx.stroke(mark, with: .color(.white.opacity(0.75)), style: StrokeStyle(lineWidth: 1, lineCap: .round))
    }

    enum TopPart { case ledge, raised }

    /// The U-shaped pocket the dial sits in, open to the front edge (closed, for clipping).
    static func pocket() -> Path {
        let T = Turntable.self
        let w = T.pocketHalfWidth, cx = T.dialAlong, front = -T.bodyInner
        var p = Path()
        p.move(to: CGPoint(x: cx - w, y: front + 2))
        p.addLine(to: CGPoint(x: cx - w, y: -T.dialOut))
        p.addArc(center: CGPoint(x: cx, y: -T.dialOut), radius: w, startAngle: .degrees(180), endAngle: .degrees(0), clockwise: false)
        p.addLine(to: CGPoint(x: cx + w, y: front + 2))
        p.closeSubpath()
        return p
    }

    /// The pocket's cut edge, open at the front.
    static func pocketRim() -> Path {
        let T = Turntable.self
        let w = T.pocketHalfWidth, cx = T.dialAlong, front = -T.bodyInner
        var p = Path()
        p.move(to: CGPoint(x: cx - w, y: front))
        p.addLine(to: CGPoint(x: cx - w, y: -T.dialOut))
        p.addArc(center: CGPoint(x: cx, y: -T.dialOut), radius: w, startAngle: .degrees(180), endAngle: .degrees(0), clockwise: false)
        p.addLine(to: CGPoint(x: cx + w, y: front))
        return p
    }

    /// The front face, drawn on the projected wall: a softly rounded top edge, the long slot the arm
    /// runs in with a small rest at its end, and a recess at the right end holding previous and next.
    private func drawFrontFace(_ ctx: inout GraphicsContext, up: (CGPoint, CGFloat) -> CGPoint, toLight: CGVector, I: Double) {
        let T = Turntable.self
        let y = -T.bodyInner
        func f(_ x: CGFloat, _ v: CGFloat) -> CGPoint { up(CGPoint(x: x, y: y), v) }
        func quad(_ x0: CGFloat, _ x1: CGFloat, _ v0: CGFloat, _ v1: CGFloat) -> Path {
            var p = Path()
            p.addLines([f(x0, v0), f(x1, v0), f(x1, v1), f(x0, v1)])
            p.closeSubpath()
            return p
        }
        // Rounded top edge: the light rolls over it.
        ctx.fill(quad(T.bodyStart, T.bodyEnd, 0.78, 1),
                 with: .linearGradient(Gradient(colors: [.white.opacity(0.05), .white.opacity(0.06 + 0.2 * I)]),
                                       startPoint: f(0, 0.78), endPoint: f(0, 1)))
        // A dark shadow line where the body's underside turns under.
        ctx.fill(quad(T.bodyStart, T.bodyEnd, 0, 0.1), with: .color(.black.opacity(0.25)))

        // The slot: cut deep, the upper lip shading its inside, the lower lip catching the light.
        let s0 = T.slotStart, s1 = T.slotEnd
        ctx.fill(quad(s0, s1, 0.36, 0.64),
                 with: .linearGradient(Gradient(colors: [Color.black, Color(red: 0.13, green: 0.07, blue: 0.03)]),
                                       startPoint: f(0, 0.64), endPoint: f(0, 0.36)))
        var lip = Path()
        lip.move(to: f(s0, 0.35)); lip.addLine(to: f(s1, 0.35))
        ctx.stroke(lip, with: .color(Color(red: 0.95, green: 0.7, blue: 0.47).opacity(0.25 + 0.3 * I)), lineWidth: 0.5)
        // The arm's rest: a little chrome stop at the slot's right end.
        var stop = Path()
        stop.move(to: f(s1 - 2.5, 0.38)); stop.addLine(to: f(s1 - 2.5, 0.62))
        chrome(&ctx, stop, width: 1.6, toLight: toLight, cap: .butt)

        // The button recess at the right end, and its two buttons.
        let r0 = T.buttonAlong(0) - 5, r1 = T.buttonAlong(1) + 5
        ctx.fill(quad(r0, r1, 0.1, 0.34), with: .color(.black.opacity(0.32)))
        var recessTop = Path()
        recessTop.move(to: f(r0, 0.34)); recessTop.addLine(to: f(r1, 0.34))
        ctx.stroke(recessTop, with: .color(.black.opacity(0.5)), lineWidth: 0.6)
        for i in 0..<2 {
            let bx = T.buttonAlong(i)
            let pressed = m.pressedDeckButton == i
            let dv: CGFloat = pressed ? -0.03 : 0
            let key = quad(bx - 3.4, bx + 3.4, 0.14 + dv, 0.31 + dv)
            ctx.fill(key, with: .linearGradient(Gradient(colors: [Color(white: pressed ? 0.12 : 0.22), Color(white: 0.08)]),
                                                startPoint: f(bx, 0.31), endPoint: f(bx, 0.14)))
            ctx.stroke(key, with: .color(.white.opacity(pressed ? 0.06 : 0.14)), lineWidth: 0.35)
            // ◀◀ or ▶▶, engraved small.
            let mid = f(bx, 0.225 + dv)
            let dir: CGFloat = i == 0 ? -1 : 1
            var glyph = Path()
            for k in [-1.0, 0.6] {
                let cx = mid.x + CGFloat(k) * 0.9
                glyph.move(to: CGPoint(x: cx + dir * 0.9, y: mid.y))
                glyph.addLine(to: CGPoint(x: cx - dir * 0.6, y: mid.y - 0.75))
                glyph.addLine(to: CGPoint(x: cx - dir * 0.6, y: mid.y + 0.75))
                glyph.closeSubpath()
            }
            ctx.fill(glyph, with: .color(Color(white: 0.75).opacity(0.8)))
        }
    }

    private func drawTop(_ ctx: inout GraphicsContext, toLight: CGVector, la: Double, I: Double, glint: CGFloat = 0, part: TopPart) {
        let T = Turntable.self
        let body = CGRect(x: T.bodyStart, y: -T.bodyOuter, width: T.bodyEnd - T.bodyStart, height: T.bodyThickness)
        let bodyPath = Path(roundedRect: body, cornerRadius: T.bodyCorner)
        ctx.clip(to: DeckLayer.pocket(), options: part == .ledge ? [] : .inverse)

        ctx.drawLayer { l in
            l.clip(to: bodyPath)
            l.fill(bodyPath, with: .linearGradient(Gradient(colors: [hex(0xA4703F), hex(0x95653F), hex(0x8A5A37)]),
                                                   startPoint: CGPoint(x: 0, y: -T.bodyOuter), endPoint: CGPoint(x: 0, y: -T.bodyInner)))
            var fig = l
            fig.addFilter(.blur(radius: 2))
            for g in WoodGrain.figure {
                fig.stroke(g.path, with: .color(g.light ? hex(0xE0A468).opacity(g.alpha * 1.4) : hex(0x5A2C10).opacity(g.alpha * 1.6)), lineWidth: g.width)
            }
            for g in WoodGrain.lines {
                l.stroke(g.path, with: .color(g.light ? hex(0xD69A5E).opacity(g.alpha * 0.45) : hex(0x4E2810).opacity(g.alpha * 0.45)), lineWidth: g.width * 0.55)
            }
            l.fill(WoodGrain.pores, with: .color(hex(0x3E1E0A).opacity(0.18)))
            if part == .ledge {
                // The pocket's floor, in the shade of its walls; darkest at the back.
                l.fill(bodyPath, with: .linearGradient(Gradient(colors: [.black.opacity(0.4), .black.opacity(0.12)]),
                                                       startPoint: CGPoint(x: 0, y: -T.dialOut - T.pocketHalfWidth), endPoint: CGPoint(x: 0, y: -T.bodyInner)))
            }

            // The top is very slightly crowned: brighter along the half that faces the light.
            let crown = toLight.dy < 0 ? body.minY : body.maxY
            l.fill(bodyPath, with: .linearGradient(Gradient(colors: [.white.opacity(0.09 * I * abs(toLight.dy) + 0.02), .clear]),
                                                   startPoint: CGPoint(x: 0, y: crown), endPoint: CGPoint(x: 0, y: body.midY)))

            // A crisp chamfer round the top face.
            let c: CGFloat = 1.8
            let o = body, i = body.insetBy(dx: c, dy: c)
            let faces: [([CGPoint], CGVector)] = [
                ([CGPoint(x: o.minX, y: o.minY), CGPoint(x: o.maxX, y: o.minY), CGPoint(x: i.maxX, y: i.minY), CGPoint(x: i.minX, y: i.minY)], CGVector(dx: 0, dy: -1)),
                ([CGPoint(x: o.minX, y: o.maxY), CGPoint(x: o.maxX, y: o.maxY), CGPoint(x: i.maxX, y: i.maxY), CGPoint(x: i.minX, y: i.maxY)], CGVector(dx: 0, dy: 1)),
                ([CGPoint(x: o.minX, y: o.minY), CGPoint(x: o.minX, y: o.maxY), CGPoint(x: i.minX, y: i.maxY), CGPoint(x: i.minX, y: i.minY)], CGVector(dx: -1, dy: 0)),
                ([CGPoint(x: o.maxX, y: o.minY), CGPoint(x: o.maxX, y: o.maxY), CGPoint(x: i.maxX, y: i.maxY), CGPoint(x: i.maxX, y: i.minY)], CGVector(dx: 1, dy: 0)),
            ]
            for (pts, n) in faces {
                var f = Path()
                f.addLines(pts)
                f.closeSubpath()
                let k = n.dx * toLight.dx + n.dy * toLight.dy
                l.fill(f, with: .color(k > 0 ? .white.opacity(0.10 + 0.36 * k * I) : .black.opacity(0.08 - 0.28 * k)))
            }
            let mid = CGPoint(x: body.midX, y: body.midY)
            l.fill(bodyPath, with: .linearGradient(Gradient(stops: [
                .init(color: .white.opacity(0.10 * I), location: 0),
                .init(color: .white.opacity(0.02), location: 0.45),
                .init(color: .black.opacity(0.06), location: 1),
            ]), startPoint: CGPoint(x: mid.x + toLight.dx * 40, y: mid.y + toLight.dy * 14),
               endPoint: CGPoint(x: mid.x - toLight.dx * 40, y: mid.y - toLight.dy * 14)))
        }
        // Satin lacquer glint: slides along the top as the record tilts.
        if part == .raised {
            // The cut edge of the pocket catches the light.
            ctx.stroke(DeckLayer.pocketRim(), with: .color(.white.opacity(0.10 + 0.22 * I)), lineWidth: 0.5)
        }
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 5))
            let gx = body.midX + 18 + glint + toLight.dx * 20
            l.fill(Path(ellipseIn: CGRect(x: gx - 32, y: body.minY + 4, width: 64, height: 9)),
                   with: .color(.white.opacity(0.10 + 0.14 * I)))
        }
        ctx.stroke(bodyPath, with: .color(hex(0x3A1E0C).opacity(0.55)), lineWidth: 0.6)

        // Start dial on the ledge: turns to "on" while the music plays.
        let dc = CGPoint(x: T.dialAlong, y: -T.dialOut)
        let dr = T.dialRadius
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 1.2))
            l.fill(Path(ellipseIn: CGRect(x: dc.x - dr - toLight.dx * 1.5, y: dc.y - dr - toLight.dy * 1.5 + 0.6, width: dr * 2, height: dr * 2)),
                   with: .color(.black.opacity(0.45)))
        }
        let dial = Path(ellipseIn: CGRect(x: dc.x - dr, y: dc.y - dr, width: dr * 2, height: dr * 2))
        drawMetal(&ctx, dial, la: la, conic: dc)
        let cap = Path(ellipseIn: CGRect(x: dc.x - 2.8, y: dc.y - 2.8, width: 5.6, height: 5.6))
        ctx.fill(cap, with: .color(Color(white: 0.16)))
        let turn = -0.6 + 1.2 * m.dialTurn.x
        var tick = Path()
        tick.move(to: CGPoint(x: dc.x + sin(turn) * 3.4, y: dc.y - cos(turn) * 3.4))
        tick.addLine(to: CGPoint(x: dc.x + sin(turn) * 5.4, y: dc.y - cos(turn) * 5.4))
        ctx.stroke(tick, with: .color(Color(white: 0.15)), style: StrokeStyle(lineWidth: 1, lineCap: .round))
    }

    /// The arm leans out of the slot in the body's front face down to the record, sharing the parallax.
    private func drawArm(_ ctx: inout GraphicsContext, toLight: CGVector, la: Double, up: (CGPoint, CGFloat) -> CGPoint) {
        let T = Turntable.self
        let s = CGFloat(m.armTravel.x)
        let lift = CGFloat(max(0, m.armLift.x))
        let shellH = 0.08 + 0.3 * lift
        let carriage = up(CGPoint(x: s + T.armLean, y: -T.slotOut), 0.5)
        let stylus = up(CGPoint(x: s, y: 0), shellH)
        let dir = CGVector(dx: stylus.x - carriage.x, dy: stylus.y - carriage.y)
        let len = hypot(dir.dx, dir.dy)
        let u = CGVector(dx: dir.dx / len, dy: dir.dy / len)
        let angle = atan2(u.dy, u.dx)
        let shellBase = CGPoint(x: stylus.x - u.dx * 9, y: stylus.y - u.dy * 9)

        var arm = Path()
        arm.move(to: carriage)
        arm.addLine(to: shellBase)

        // Shadow on the record, cast from the arm's real height: it meets the arm at the stylus.
        let reach = 1.5 + 6 * lift
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 1 + 2 * lift))
            var sh = Path()
            sh.move(to: CGPoint(x: s + T.armLean - toLight.dx * 9, y: -T.slotOut - toLight.dy * 9))
            sh.addLine(to: CGPoint(x: s - toLight.dx * reach, y: -toLight.dy * reach))
            l.stroke(sh, with: .color(.black.opacity(0.5 - 0.15 * lift)), style: StrokeStyle(lineWidth: 3, lineCap: .round))
        }

        // The carriage, a dark block riding in the slot.
        let cb = Path(roundedRect: CGRect(x: carriage.x - 4, y: carriage.y - 0.6, width: 8, height: 2.4), cornerRadius: 0.5)
        ctx.fill(cb, with: .linearGradient(Gradient(colors: [Color(white: 0.06), Color(white: 0.24)]),
                                           startPoint: CGPoint(x: carriage.x, y: carriage.y - 0.6), endPoint: CGPoint(x: carriage.x, y: carriage.y + 1.8)))
        // Dark anodised arm tube.
        let side = CGVector(dx: -u.dy, dy: u.dx)
        tube(&ctx, arm, width: 3.2, toLight: toLight, dark: Color(white: 0.07), mid: Color(white: 0.22),
             hi: .white.opacity(0.12 + 0.12 * m.light.intensity), cap: .butt)

        // Where the stylus sits in the groove: a pin-prick of contact shadow.
        if lift < 0.15 {
            let k = 1 - lift / 0.15
            ctx.drawLayer { l in
                l.addFilter(.blur(radius: 0.8))
                l.fill(Path(ellipseIn: CGRect(x: s - 2, y: -1.6, width: 4, height: 3.2)), with: .color(.black.opacity(0.7 * k)))
            }
        }

        // Headshell: tapered, dark like the arm, with a brushed plate, two screws, and a wire finger lift.
        let xf = CGAffineTransform(translationX: stylus.x, y: stylus.y).rotated(by: angle)
        func poly(_ pts: [(CGFloat, CGFloat)]) -> Path {
            var p = Path()
            p.addLines(pts.map { CGPoint(x: $0.0, y: $0.1) })
            p.closeSubpath()
            return p.applying(xf)
        }
        let cart = poly([(-3, -3.1), (4.2, -3.1), (4.2, 3.1), (-3, 3.1)])
        let shell = poly([(-10, -2.2), (2.6, -3.5), (4.6, -3.1), (4.6, 3.1), (2.6, 3.5), (-10, 2.2)])
        let plate = poly([(-6.5, -1.5), (2.2, -2.5), (3.4, -2.2), (3.4, 2.2), (2.2, 2.5), (-6.5, 1.5)])
        let liftSide: CGFloat = 1
        var finger = Path()
        finger.move(to: CGPoint(x: -1, y: 3.2 * liftSide))
        finger.addQuadCurve(to: CGPoint(x: -4, y: 9.5 * liftSide), control: CGPoint(x: 1.5, y: 7 * liftSide))
        let fingerP = finger.applying(xf)
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 0.6 + 1.6 * lift))
            l.translateBy(x: -toLight.dx * reach - (stylus.x - s), y: -toLight.dy * reach - stylus.y)
            l.fill(shell, with: .color(.black.opacity(0.5 - 0.15 * lift)))
            l.stroke(fingerP, with: .color(.black.opacity(0.4)), lineWidth: 1)
        }
        ctx.fill(cart, with: .color(Color(white: 0.06)))
        ctx.fill(shell, with: .linearGradient(Gradient(colors: [Color(white: 0.24), Color(white: 0.07)]),
                                              startPoint: CGPoint(x: stylus.x + toLight.dx * 4, y: stylus.y + toLight.dy * 4),
                                              endPoint: CGPoint(x: stylus.x - toLight.dx * 4, y: stylus.y - toLight.dy * 4)))
        ctx.stroke(shell, with: .color(.white.opacity(0.22)), lineWidth: 0.35)
        drawMetal(&ctx, plate, la: la)
        for dy in [-1.4, 1.4] {
            let sp = CGPoint(x: 0.6, y: dy).applying(xf)
            ctx.fill(Path(ellipseIn: CGRect(x: sp.x - 0.65, y: sp.y - 0.65, width: 1.3, height: 1.3)), with: .color(Color(white: 0.22)))
        }
        chrome(&ctx, fingerP, width: 1.1, toLight: toLight)
        // In play, the cantilever reaches from the cartridge's nose down into the groove.
        if lift < 0.2 {
            var cant = Path()
            cant.move(to: CGPoint(x: 4.2, y: 0).applying(xf))
            cant.addLine(to: CGPoint(x: 6.2, y: 0).applying(xf))
            ctx.stroke(cant, with: .color(Color(white: 0.75).opacity(1 - Double(lift) / 0.2)), lineWidth: 0.45)
        }
    }

    /// A round rod: dark edges, its body, and a line of light along the side facing the light.
    private func tube(_ ctx: inout GraphicsContext, _ p: Path, width w: CGFloat, toLight: CGVector,
                      dark: Color, mid: Color, hi: Color, cap: CGLineCap = .round) {
        ctx.stroke(p, with: .color(dark), style: StrokeStyle(lineWidth: w, lineCap: cap, lineJoin: .round))
        ctx.stroke(p.offsetBy(dx: toLight.dx * w * 0.1, dy: toLight.dy * w * 0.1), with: .color(mid),
                   style: StrokeStyle(lineWidth: w * 0.6, lineCap: cap, lineJoin: .round))
        ctx.stroke(p.offsetBy(dx: toLight.dx * w * 0.22, dy: toLight.dy * w * 0.22), with: .color(hi),
                   style: StrokeStyle(lineWidth: max(0.45, w * 0.2), lineCap: cap, lineJoin: .round))
    }

    private func chrome(_ ctx: inout GraphicsContext, _ p: Path, width w: CGFloat, toLight: CGVector, cap: CGLineCap = .round) {
        tube(&ctx, p, width: w, toLight: toLight, dark: Color(white: 0.24), mid: Color(white: 0.66), hi: Color(white: 1), cap: cap)
    }

    /// Brushed aluminium, lit from `la`.
    private func drawMetal(_ ctx: inout GraphicsContext, _ path: Path, la: Double, conic center: CGPoint? = nil) {
        let b = path.boundingRect
        if let c = center {
            ctx.fill(path, with: .conicGradient(Gradient(colors: [Color(white: 0.92), Color(white: 0.62), Color(white: 0.86), Color(white: 0.58), Color(white: 0.92)]),
                                                center: c, angle: .radians(la)))
        } else {
            ctx.fill(path, with: .linearGradient(Gradient(colors: [Color(white: 0.93), Color(white: 0.66)]),
                                                 startPoint: CGPoint(x: b.midX + cos(la) * b.width / 2, y: b.midY + sin(la) * b.height / 2),
                                                 endPoint: CGPoint(x: b.midX - cos(la) * b.width / 2, y: b.midY - sin(la) * b.height / 2)))
        }
        ctx.stroke(path, with: .color(.black.opacity(0.3)), lineWidth: 0.5)
    }
}

/// Fixed teak grain along the body: long gently wandering lines, a few lighter streaks.
enum WoodGrain {
    struct Line { let path: Path; let width: Double; let alpha: Double; let light: Bool }

    /// Open pores: short dark flecks running with the grain.
    static let pores: Path = {
        let T = Turntable.self
        var rng = SplitMix(seed: 99)
        var p = Path()
        for _ in 0..<45 {
            let x = Double(T.bodyStart) + rng.next() * Double(T.bodyEnd - T.bodyStart)
            let y = -Double(T.bodyOuter) + rng.next() * Double(T.bodyThickness)
            let len = 1.2 + rng.next() * 2.4
            p.addRoundedRect(in: CGRect(x: x, y: y, width: len, height: 0.5), cornerSize: CGSize(width: 0.25, height: 0.25))
        }
        return p
    }()

    /// Broad, soft streaks of darker and lighter wood under the fine grain: the figure of the board.
    static let figure: [Line] = {
        let T = Turntable.self
        var rng = SplitMix(seed: 4242)
        var out: [Line] = []
        let x0 = Double(T.bodyStart) - 4, x1 = Double(T.bodyEnd) + 4
        let top = -Double(T.bodyOuter), bottom = -Double(T.bodyInner)
        for i in 0..<9 {
            let y0 = top + (bottom - top) * rng.next()
            let amp = 1.5 + 3 * rng.next(), f = 0.015 + 0.02 * rng.next(), ph = rng.next() * 6.28
            var path = Path()
            var x = x0
            path.move(to: CGPoint(x: x, y: y0 + amp * sin(x * f + ph)))
            while x < x1 { x += 6; path.addLine(to: CGPoint(x: x, y: y0 + amp * sin(x * f + ph))) }
            out.append(Line(path: path, width: 2.5 + 5 * rng.next(), alpha: 0.05 + 0.08 * rng.next(), light: i % 3 == 0))
        }
        return out
    }()

    static let lines: [Line] = {
        let T = Turntable.self
        var rng = SplitMix(seed: 1234)
        var out: [Line] = []
        let x0 = Double(T.bodyStart) - 4, x1 = Double(T.bodyEnd) + 4
        let top = -Double(T.bodyOuter) - 4, bottom = -Double(T.bodyInner) + 4
        for i in 0..<58 {
            let y0 = top + (bottom - top) * rng.next()
            let amp = 0.6 + 2.2 * rng.next()
            let f1 = 0.012 + 0.02 * rng.next(), f2 = 0.05 + 0.05 * rng.next()
            let p1 = rng.next() * 6.28, p2 = rng.next() * 6.28
            let drift = (rng.next() - 0.5) * 0.05
            var path = Path()
            var x = x0
            path.move(to: CGPoint(x: x, y: y0 + amp * sin(x * f1 + p1)))
            while x < x1 {
                x += 5
                path.addLine(to: CGPoint(x: x, y: y0 + amp * sin(x * f1 + p1) + 0.35 * amp * sin(x * f2 + p2) + drift * (x - x0)))
            }
            let light = i % 7 == 3
            out.append(Line(path: path, width: light ? 1.6 + rng.next() : 0.4 + 1.1 * rng.next(),
                            alpha: light ? 0.14 : 0.07 + 0.2 * rng.next(), light: light))
        }
        return out
    }()
}
#endif
