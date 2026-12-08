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
            VinylRecord(m: m, N: N)
                .frame(width: D, height: D)
                .scaleEffect(pump)
            DeckLayer(m: m)
                .opacity(m.deckPresence.x)
        }
        .frame(width: Self.size, height: Self.size)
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

        ZStack {
            // The platter, a brushed aluminium lip just showing around the record.
            Circle()
                .fill(AngularGradient(colors: [Color(white: 0.62), Color(white: 0.86), Color(white: 0.58), Color(white: 0.80), Color(white: 0.62)],
                                      center: .center, angle: .radians(lightAngle)))
                .overlay(Circle().strokeBorder(Color.black.opacity(0.25), lineWidth: 0.6))
                .frame(width: D * 1.05, height: D * 1.05)
                .offset(x: -N.x * 3, y: N.y * 3)
            // Edge of the record, seen as you tilt it.
            Circle().fill(Color(white: 0.16)).offset(x: -N.x * 2.5, y: N.y * 2.5)

            // Black vinyl and its grooves; the grooves don't change as it turns, so they stay still.
            Circle().fill(RadialGradient(colors: [Color(white: 0.075), Color(white: 0.045)], center: .center, startRadius: 0, endRadius: r))
            Grooves(strong: false)

            // The streak of light across the grooves, facing the light and (fainter) opposite it.
            Circle()
                .fill(AngularGradient(stops: sheenStops(center: lightAngle + tiltPhase, color: light.color, strength: 0.75 + 0.6 * light.intensity),
                                      center: .center))
                .mask(Grooves(strong: true))
                .blendMode(.screen)
            Circle()
                .fill(AngularGradient(stops: sheenStops(center: lightAngle + tiltPhase, color: light.color, strength: 0.18 * light.intensity),
                                      center: .center))
                .blur(radius: 6)
                .mask(Circle())
                .blendMode(.screen)

            // The label, spinning with the record, and a few specks of dust that ride along.
            ZStack {
                CoverArt(info: m.info)
                    .frame(width: labelD, height: labelD)
                    .clipShape(Circle())
                    .saturation(1.15)
                    .colorMultiply(rgb(tint))
                Circle().strokeBorder(Color.black.opacity(0.18), lineWidth: 0.6).frame(width: labelD * 0.80, height: labelD * 0.80)
                Dust()
            }
            .frame(width: D, height: D)
            .rotationEffect(.radians(m.discAngle))
            Circle().strokeBorder(Color.black.opacity(0.35), lineWidth: 1).frame(width: labelD, height: labelD)
            // Gloss on the paper label.
            Circle()
                .fill(RadialGradient(colors: [.white.opacity(0.16 * light.intensity), .clear],
                                     center: UnitPoint(x: 0.5 + cos(lightAngle) * 0.3, y: 0.5 + sin(lightAngle) * 0.3),
                                     startRadius: 0, endRadius: labelD * 0.6))
                .frame(width: labelD, height: labelD)
                .blendMode(.screen)

            // The spindle.
            Circle().fill(Color.black.opacity(0.45)).frame(width: 7.5, height: 7.5).blur(radius: 0.6).offset(x: 0.8, y: 1)
            Circle()
                .fill(RadialGradient(colors: [Color(white: 0.97), Color(white: 0.62), Color(white: 0.4)],
                                     center: UnitPoint(x: 0.5 + cos(lightAngle) * 0.25, y: 0.5 + sin(lightAngle) * 0.25),
                                     startRadius: 0, endRadius: 3.6))
                .frame(width: 6.5, height: 6.5)

            // Rim: a fine lit edge toward the light.
            Circle()
                .strokeBorder(AngularGradient(stops: rimStops(center: lightAngle, strength: light.intensity), center: .center), lineWidth: 1.1)
        }
    }

    private func sheenStops(center: Double, color: SIMD3<Double>, strength: Double) -> [Gradient.Stop] {
        let count = 72
        let c = rgb(mix(SIMD3(1, 1, 1), color, 0.35))
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let near = remainder(a - center, 2 * .pi), far = remainder(a - center - .pi, 2 * .pi)
            let w = 0.78 * exp(-near * near / 0.08) + 0.40 * exp(-far * far / 0.08) + 0.08 * exp(-near * near / 0.8)
            return .init(color: c.opacity(min(1, w * strength)), location: Double(i) / Double(count))
        }
    }

    private func rimStops(center: Double, strength: Double) -> [Gradient.Stop] {
        let count = 48
        return (0...count).map { i in
            let a = Double(i) / Double(count) * 2 * .pi
            let d = remainder(a - center, 2 * .pi)
            let w = exp(-(d * d) / 0.6)
            return .init(color: w > 0.1 ? Color.white.opacity(0.45 * w * strength) : .black.opacity(0.5), location: Double(i) / Double(count))
        }
    }
}

/// Concentric grooves with the gaps between songs. `strong` draws them as a mask for the sheen.
struct Grooves: View {
    let strong: Bool

    var body: some View {
        Canvas { ctx, size in
            let c = CGPoint(x: size.width / 2, y: size.height / 2)
            let r = Double(size.width) / 2
            var rng = SplitMix(seed: 7)
            let inner = Double(Turntable.labelRadius) / Double(Metrics.discDiameter / 2) * r
            let gaps = [0.615, 0.705, 0.835].map { $0 * r }
            var rad = inner + 3
            while rad < r * 0.975 {
                let inGap = gaps.contains { abs($0 - rad) < 0.7 }
                let v = rng.next()
                let ring = Path(ellipseIn: CGRect(x: c.x - rad, y: c.y - rad, width: rad * 2, height: rad * 2))
                if strong {
                    // Bright where the groove walls catch light, dark in the smooth gaps between songs.
                    ctx.stroke(ring, with: .color(.white.opacity(inGap ? 0.12 : 0.3 + 0.7 * v)), lineWidth: 0.55)
                } else {
                    ctx.stroke(ring, with: .color(inGap ? .black.opacity(0.45) : .white.opacity(0.02 + 0.045 * v)), lineWidth: inGap ? 1.1 : 0.45)
                }
                rad += inGap ? 1.4 : 1.05 + 0.35 * rng.next()
            }
            // The smooth lead-in at the rim and run-out by the label.
            let lead = Path(ellipseIn: CGRect(x: c.x - r * 0.985, y: c.y - r * 0.985, width: r * 1.97, height: r * 1.97))
            ctx.stroke(lead, with: .color(.white.opacity(strong ? 0.35 : 0.05)), lineWidth: 2)
        }
        .allowsHitTesting(false)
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
            // Local frame: SwiftUI y down, body on top. Turn it to the deck's side.
            let rot = Double.pi / 2 - m.deckAngle.x
            ctx.translateBy(x: size.width / 2, y: size.height / 2)
            ctx.rotate(by: .radians(rot))

            let light = m.light
            let L = light.direction
            let la = atan2(-L.y, L.x) - rot                      // where the light comes from, in this frame
            let toLight = CGVector(dx: cos(la), dy: sin(la))
            let I = light.intensity
            let tint = rgb(mix(SIMD3(1, 1, 1), light.color, 0.12) * min(1.0, max(0.78, light.ambient + 0.5 + I * 0.35)))

            let body = CGRect(x: T.bodyStart, y: -T.bodyOuter, width: T.bodyEnd - T.bodyStart, height: T.bodyThickness)
            let bodyPath = Path(roundedRect: body, cornerRadius: T.bodyCorner)

            // Shadow thrown by the body, onto the desk and the record's edge.
            ctx.drawLayer { l in
                l.addFilter(.blur(radius: 7))
                l.translateBy(x: -toLight.dx * 9, y: -toLight.dy * 9 + 3)
                l.fill(bodyPath, with: .color(Color(red: 0.03, green: 0.02, blue: 0.02).opacity(0.30 + 0.25 * I)))
            }

            // Where the top face steps down to the ledge the dial sits on: a concave sweep across the body.
            let stepX = T.dialAlong + T.dialRadius + 8
            var raised = Path()
            raised.move(to: CGPoint(x: stepX - 7, y: body.minY))
            raised.addLine(to: CGPoint(x: body.maxX, y: body.minY))
            raised.addLine(to: CGPoint(x: body.maxX, y: body.maxY))
            raised.addLine(to: CGPoint(x: stepX + 12, y: body.maxY))
            raised.addQuadCurve(to: CGPoint(x: stepX - 7, y: body.minY), control: CGPoint(x: stepX - 6, y: body.maxY - 6))
            var stepEdge = Path()
            stepEdge.move(to: CGPoint(x: stepX + 12, y: body.maxY))
            stepEdge.addQuadCurve(to: CGPoint(x: stepX - 7, y: body.minY), control: CGPoint(x: stepX - 6, y: body.maxY - 6))

            // Teak.
            ctx.drawLayer { l in
                l.clip(to: bodyPath)
                l.fill(bodyPath, with: .linearGradient(Gradient(colors: [hex(0xB8763F), hex(0xA9673A), hex(0x9A5A2F)]),
                                                       startPoint: CGPoint(x: 0, y: -T.bodyOuter), endPoint: CGPoint(x: 0, y: -T.bodyInner)))
                for g in WoodGrain.lines {
                    l.stroke(g.path, with: .color(g.light ? hex(0xD69A5E).opacity(g.alpha) : hex(0x4E2810).opacity(g.alpha)), lineWidth: g.width)
                }
                // The lower ledge sits in the raised part's shade.
                var ledge = l
                ledge.clip(to: raised, options: .inverse)
                ledge.fill(bodyPath, with: .color(.black.opacity(0.13)))
                // The wall of the step, lit or shaded by which way it faces.
                let wallLit = -toLight.dx
                l.stroke(stepEdge.offsetBy(dx: -1.4, dy: 0),
                         with: .color(wallLit > 0 ? .white.opacity(0.08 + 0.3 * wallLit * I) : .black.opacity(0.18 - 0.3 * wallLit)),
                         lineWidth: 2.8)
                l.stroke(stepEdge, with: .color(.white.opacity(0.10 + 0.2 * I)), lineWidth: 0.6)

                // A crisp chamfer around the top face: each side catches the light or falls into shade.
                let c: CGFloat = 2.6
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
                    l.fill(f, with: .color(k > 0 ? .white.opacity(0.06 + 0.34 * k * I) : .black.opacity(0.10 - 0.32 * k)))
                }
                l.stroke(Path(i), with: .color(.white.opacity(0.06 + 0.08 * I)), lineWidth: 0.5)

                // Satin lacquer: a broad, faint sheen toward the light.
                let mid = CGPoint(x: (T.bodyStart + T.bodyEnd) / 2, y: -T.bodyMid)
                l.fill(bodyPath, with: .linearGradient(Gradient(stops: [
                    .init(color: .white.opacity(0.10 * I), location: 0),
                    .init(color: .white.opacity(0.02), location: 0.45),
                    .init(color: .black.opacity(0.08), location: 1),
                ]), startPoint: CGPoint(x: mid.x + toLight.dx * 60, y: mid.y + toLight.dy * 22),
                   endPoint: CGPoint(x: mid.x - toLight.dx * 60, y: mid.y - toLight.dy * 22)))
            }
            ctx.stroke(bodyPath, with: .color(hex(0x3A1E0C).opacity(0.6)), lineWidth: 0.7)

            // Two aluminium wall plates on the far edge, like the brackets that hold it to the wall.
            for x in [T.bodyStart + 22, T.bodyEnd - 30] {
                let plate = CGRect(x: x - 11, y: -T.bodyOuter + 4, width: 22, height: 8)
                drawMetal(&ctx, Path(roundedRect: plate, cornerRadius: 1), la: la)
                for sx in [-5.0, 5.0] {
                    ctx.fill(Path(ellipseIn: CGRect(x: x + sx - 1.4, y: plate.midY - 1.4, width: 2.8, height: 2.8)), with: .color(Color(white: 0.18)))
                }
            }

            // The slot the carriage runs in.
            let slot = CGRect(x: T.slotStart, y: -T.slotOut - 3, width: T.slotEnd - T.slotStart, height: 6)
            let slotPath = Path(roundedRect: slot, cornerRadius: 1)
            ctx.fill(slotPath, with: .color(hex(0x170C05)))
            ctx.drawLayer { l in
                l.clip(to: slotPath)
                l.addFilter(.blur(radius: 0.8))
                l.stroke(slotPath.offsetBy(dx: -toLight.dx * 1.2, dy: -toLight.dy * 1.2), with: .color(.black), lineWidth: 2)
            }
            ctx.stroke(slotPath.offsetBy(dx: 0, dy: 0.6), with: .color(.white.opacity(0.12)), lineWidth: 0.5)

            // Start dial: turns to "on" while the music plays.
            let dc = CGPoint(x: T.dialAlong, y: -T.dialOut)
            let dr = T.dialRadius
            ctx.drawLayer { l in
                l.addFilter(.blur(radius: 2))
                l.fill(Path(ellipseIn: CGRect(x: dc.x - dr - toLight.dx * 2, y: dc.y - dr - toLight.dy * 2 + 1, width: dr * 2, height: dr * 2)),
                       with: .color(.black.opacity(0.45)))
            }
            let dial = Path(ellipseIn: CGRect(x: dc.x - dr, y: dc.y - dr, width: dr * 2, height: dr * 2))
            drawMetal(&ctx, dial, la: la, conic: dc)
            let cap = Path(ellipseIn: CGRect(x: dc.x - 4.6, y: dc.y - 4.6, width: 9.2, height: 9.2))
            ctx.fill(cap, with: .color(Color(white: 0.16)))
            ctx.stroke(cap, with: .color(.white.opacity(0.18)), lineWidth: 0.5)
            let turn = -0.6 + 1.2 * m.dialTurn.x
            var tick = Path()
            tick.move(to: CGPoint(x: dc.x + sin(turn) * 5.6, y: dc.y - cos(turn) * 5.6))
            tick.addLine(to: CGPoint(x: dc.x + sin(turn) * 8.8, y: dc.y - cos(turn) * 8.8))
            ctx.stroke(tick, with: .color(Color(white: 0.15)), style: StrokeStyle(lineWidth: 1.4, lineCap: .round))

            drawArm(&ctx, toLight: toLight, la: la, tint: tint)
        }
        .allowsHitTesting(false)
    }

    private func drawArm(_ ctx: inout GraphicsContext, toLight: CGVector, la: Double, tint: Color) {
        let T = Turntable.self
        let s = CGFloat(m.armTravel.x)
        let lift = CGFloat(max(0, m.armLift.x))
        let carriage = CGPoint(x: s + T.armLean, y: -T.slotOut)
        let stylus = CGPoint(x: s, y: 0)
        let dir = CGVector(dx: stylus.x - carriage.x, dy: stylus.y - carriage.y)
        let len = hypot(dir.dx, dir.dy)
        let u = CGVector(dx: dir.dx / len, dy: dir.dy / len)
        let angle = atan2(u.dy, u.dx)
        let shellBase = CGPoint(x: stylus.x - u.dx * 9, y: stylus.y - u.dy * 9)

        var arm = Path()
        arm.move(to: carriage)
        arm.addLine(to: shellBase)
        let shell = Path(roundedRect: CGRect(x: -6, y: -5.5, width: 17, height: 11), cornerRadius: 1)
            .applying(CGAffineTransform(translationX: stylus.x, y: stylus.y).rotated(by: angle).translatedBy(x: -7, y: 0))

        // The arm's shadow drops further away as it lifts.
        let reach = 1.8 + 7 * lift
        ctx.drawLayer { l in
            l.addFilter(.blur(radius: 1.1 + 2.4 * lift))
            l.translateBy(x: -toLight.dx * reach, y: -toLight.dy * reach + 1.5 * lift)
            l.stroke(arm, with: .color(.black.opacity(0.55 - 0.15 * lift)), style: StrokeStyle(lineWidth: 4, lineCap: .round))
            l.fill(shell, with: .color(.black.opacity(0.55 - 0.15 * lift)))
        }

        // Carriage in the slot.
        let carr = Path(roundedRect: CGRect(x: carriage.x - 8, y: carriage.y - 5, width: 16, height: 10), cornerRadius: 1.2)
        ctx.fill(carr, with: .linearGradient(Gradient(colors: [Color(white: 0.30), Color(white: 0.14)]),
                                             startPoint: CGPoint(x: carriage.x + toLight.dx * 6, y: carriage.y + toLight.dy * 6),
                                             endPoint: CGPoint(x: carriage.x - toLight.dx * 6, y: carriage.y - toLight.dy * 6)))
        ctx.stroke(carr, with: .color(.white.opacity(0.14)), lineWidth: 0.5)

        // Lifted, the arm comes a touch toward you.
        var near = ctx
        let grow = 1 + 0.035 * lift
        near.translateBy(x: stylus.x, y: stylus.y)
        near.scaleBy(x: grow, y: grow)
        near.translateBy(x: -stylus.x, y: -stylus.y)

        // Dark anodised tube with a thin line of light along its top.
        near.stroke(arm, with: .color(hex(0x1E1F22)), style: StrokeStyle(lineWidth: 4, lineCap: .round))
        let side = CGVector(dx: -u.dy, dy: u.dx)
        let toward: CGFloat = side.dx * toLight.dx + side.dy * toLight.dy >= 0 ? 1 : -1
        near.stroke(arm.offsetBy(dx: side.dx * toward * 0.9, dy: side.dy * toward * 0.9),
                    with: .color(.white.opacity(0.16 + 0.22 * m.light.intensity)), style: StrokeStyle(lineWidth: 0.8, lineCap: .round))

        // Headshell: dark body, brushed plate, and a little finger lift off its side.
        var lift1 = Path()
        let liftBase = CGPoint(x: stylus.x - u.dx * 4, y: stylus.y - u.dy * 4)
        lift1.move(to: liftBase)
        lift1.addLine(to: CGPoint(x: liftBase.x + side.dx * 10, y: liftBase.y + side.dy * 10))
        near.stroke(lift1, with: .color(Color(white: 0.7)), style: StrokeStyle(lineWidth: 1.4, lineCap: .round))
        near.fill(shell, with: .color(hex(0x26272A)))
        let plate = Path(roundedRect: CGRect(x: -4, y: -4, width: 9, height: 8), cornerRadius: 0.6)
            .applying(CGAffineTransform(translationX: stylus.x, y: stylus.y).rotated(by: angle).translatedBy(x: -9, y: 0))
        drawMetal(&near, plate, la: la)
        near.stroke(shell, with: .color(.white.opacity(0.18)), lineWidth: 0.5)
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
