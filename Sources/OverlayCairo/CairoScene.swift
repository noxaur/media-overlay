#if canImport(CGtk)
import CGtk
import Foundation
import OverlayCore
import PlatformInterface

/// The whole overlay drawn with Cairo: shadow on the desk, the tilted disc with its scribble halo, and the stash tab.
/// A port of OverlayUI's DiscScene; the same model drives both, so they move the same way.
public final class CairoScene {
    let m: Model
    private let cover = CoverPrint()

    public init(model: Model) { m = model }

    public func draw(_ cr: OpaquePointer, width W: Double, height Hh: Double) {
        cairo_save(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_CLEAR)
        cairo_paint(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_OVER)

        let D = Double(Metrics.discDiameter), r = D / 2
        let rx = m.tiltX.x * .pi / 180, ry = m.tiltY.x * .pi / 180
        let N = SIMD3(sin(ry), sin(rx), cos(rx) * cos(ry)).normalized
        let L = m.light.direction
        let lift = m.lift.x
        let pump = 1 + 0.018 * Double(m.analyzer.bass) + 0.01 * lift
        let scale = m.discScale
        // Shrinking into the tray: the scribble lets go first, then the record hands over to the icon.
        let haloFade = 1 - smoothstep(0.4, 0.75, m.menubar.x)
        let discFade = 1 - smoothstep(0.85, 1.0, m.menubar.x)
        let stashFade = 1 - smoothstep(0.55, 0.95, m.stash.x)

        cairo_translate(cr, W / 2, Hh / 2)

        // Contact shadow on the desktop, thrown away from the light; longer when the sun is low.
        let shadowAlpha = (0.20 + 0.22 * m.light.intensity) * (1 - m.stash.x) * haloFade
        if shadowAlpha > 0.005 {
            let reach = (16 + 7 * lift) / max(0.35, L.z) * (0.4 + 0.6 * m.light.intensity)
            let sx = max(-44, min(44, -L.x * reach)), sy = max(-44, min(44, L.y * reach))
            cairo_save(cr)
            cairo_scale(cr, scale, scale)
            cairo_translate(cr, sx + m.bob.width * 0.4, sy - m.bob.height * 0.6 + 6)
            let blur = 12 + 5 * lift
            cairo_scale(cr, D * 0.96 / 2, D * 0.93 / 2)
            let k = blur / (D * 0.48)
            let ink = RGBA(0.02, 0.03, 0.08)
            Pattern.radial(0, 0, 0, 1 + k, [(0, ink.alpha(shadowAlpha)), ((1 - k) / (1 + k), ink.alpha(shadowAlpha * 0.9)),
                                             (1, ink.alpha(0))]).use(cr)
            cairo_new_path(cr)
            cr.circle(0, 0, 1 + k)
            cairo_fill(cr)
            cairo_restore(cr)
        }

        // The tilt: SwiftUI's rotation3DEffect, as the foreshortening it causes.
        func tilt() {
            let angle = hypot(rx, ry)
            guard angle > 1e-4 else { return }
            let squashDir = atan2(rx, -ry)   // perpendicular to the axis (rx, ry)
            cairo_rotate(cr, squashDir)
            cairo_scale(cr, cos(angle), 1)
            cairo_rotate(cr, -squashDir)
        }

        let haloAlpha = stashFade * haloFade * max(0, min(1, m.scribble.x))
        if haloAlpha > 0.005 {
            cairo_save(cr)
            cairo_scale(cr, scale, scale)
            cairo_translate(cr, m.bob.width, m.bob.height)
            tilt()
            cairo_scale(cr, pump, pump)
            cairo_push_group(cr)
            drawHalo(cr, radius: r)
            cairo_pop_group_to_source(cr)
            cairo_paint_with_alpha(cr, haloAlpha)
            cairo_restore(cr)
        }

        let discAlpha = stashFade * discFade
        if discAlpha > 0.005 {
            cairo_save(cr)
            cairo_scale(cr, scale, scale)
            cairo_translate(cr, m.bob.width, m.bob.height)
            tilt()
            cairo_scale(cr, pump, pump)
            cairo_push_group(cr)
            drawDisc(cr, N: N)
            cairo_pop_group_to_source(cr)
            cairo_paint_with_alpha(cr, discAlpha)
            cairo_restore(cr)
        }

        let tabAlpha = smoothstep(0.6, 1.0, m.stash.x)
        if tabAlpha > 0.005 {
            cairo_save(cr)
            cairo_translate(cr, m.tabSide == .right ? -(r + 48) : (r + 48), 0)
            cairo_push_group(cr)
            drawTab(cr)
            cairo_pop_group_to_source(cr)
            cairo_paint_with_alpha(cr, tabAlpha)
            cairo_restore(cr)
        }
        cairo_restore(cr)
    }

    // MARK: disc

    private func drawDisc(_ cr: OpaquePointer, N: SIMD3<Double>) {
        let D = Double(Metrics.discDiameter), r = D / 2
        let light = m.light
        let L = light.direction
        let H = (L + SIMD3(0, 0, 1)).normalized
        let diffuse = max(0, N.dot(SIMD3(L.x, L.y, max(L.z, 0.2)).normalized))
        let brightness = min(1.0, max(0.80, light.ambient + 0.45 + light.intensity * diffuse * 0.5))
        let tint = mix(SIMD3(1, 1, 1), light.color, 0.11) * brightness
        let spec = pow(max(0, N.dot(H)), 6) * light.intensity
        let lightAngle = atan2(-L.y, L.x)   // y-down angle the light comes from
        let tiltPhase = (m.tiltX.x - m.tiltY.x) * 0.035

        // Everything sits inside the disc, with the spindle hole punched out.
        cr.clipRing(r * 0.09, r)

        // Edge thickness: the rim side turned toward you peeks out behind the face.
        cairo_save(cr)
        cairo_translate(cr, -N.x * 4, N.y * 4)
        Pattern.linear(0, -r, 0, r, [(0, RGBA(white: 0.72, 0.9)), (1, RGBA(white: 0.42, 0.9))]).use(cr)
        cairo_new_path(cr)
        cr.circle(0, 0, r)
        cairo_fill(cr)
        cairo_restore(cr)

        // Clear polycarbonate base.
        Pattern.radial(0, 0, 0, r, [(0, RGBA(white: 0.94, 0.55)), (1, RGBA(white: 0.80, 0.75))]).use(cr)
        cairo_new_path(cr)
        cr.circle(0, 0, r)
        cairo_fill(cr)

        // Metallised band between the hub and the print.
        let bandOuter = D * 0.285 / 2, bandInner = D * 0.22 / 2
        cairo_save(cr)
        cr.clipRing(bandInner, bandOuter)
        let metal = [0.70, 0.84, 0.66, 0.82, 0.70]
        cr.conic(radius: bandOuter + 1, segments: 96) { a in
            var u = (a - lightAngle) / (2 * .pi)
            u -= floor(u)
            let x = u * Double(metal.count - 1)
            let i = min(metal.count - 2, Int(x))
            let w = mix(metal[i], metal[i + 1], x - Double(i))
            return RGBA(w * tint.x, w * tint.y, w * tint.z)
        }
        cairo_restore(cr)

        // Stacking ring and inner lip of the hub.
        cr.strokeBorder(D * 0.20 / 2, 0.8, RGBA(white: 1, 0.35))
        cr.strokeBorder(D * 0.19 / 2, 0.6, RGBA(white: 0, 0.07))
        cr.strokeBorder(D * 0.21 / 2, D * 0.015, RGBA(white: 0.6, 0.3))

        // The print, spinning with the record, tinted by the light.
        let printR = D * 0.975 / 2
        cairo_save(cr)
        cr.clipRing(D * 0.135, printR)
        cairo_rotate(cr, m.discAngle)
        cairo_push_group(cr)
        cover.draw(cr, info: m.info, side: D * 0.975)
        LabelPrint.draw(cr, info: m.info, D: D)
        cairo_set_operator(cr, CAIRO_OPERATOR_MULTIPLY)
        cr.fillCircle(0, 0, printR, RGBA(tint))
        cairo_pop_group_to_source(cr)
        cairo_paint(cr)
        cairo_restore(cr)

        // Diffraction rainbow, aligned with the light; slides through hues as you tilt.
        let strength = 0.75 * light.intensity
        let rainbow: (Double) -> RGBA = { a in
            var best = 0.0, hue = 0.0
            for c in [lightAngle, lightAngle + .pi] {
                let d = remainder(a - c, 2 * .pi)
                let w = exp(-(d * d) / (2 * 0.42 * 0.42))
                if w > best { best = w; hue = (d / 0.42 * 0.35 + 0.5 + tiltPhase).truncatingRemainder(dividingBy: 1) }
            }
            if hue < 0 { hue += 1 }
            return RGBA.hsb(hue, 0.75, 1, best * strength)
        }
        cairo_save(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_ADD)
        for (inner, outer, alpha) in [(r * 0.955, r, 1.0), (bandInner, bandOuter, 1.0), (0, r, 0.04)] {
            cairo_save(cr)
            cr.clipRing(inner, outer)
            cairo_push_group(cr)
            cr.conic(radius: r + 1, segments: 96, rainbow)
            cairo_pop_group_to_source(cr)
            cairo_paint_with_alpha(cr, alpha)
            cairo_restore(cr)
        }
        cairo_restore(cr)

        // Specular sheen: stays put while the record turns underneath.
        let lc = RGBA(light.color)
        cairo_save(cr)
        cairo_set_operator(cr, CAIRO_OPERATOR_SCREEN)
        let off = (x: (H.x - N.x) * r * 2.2, y: -(H.y - N.y) * r * 2.2)
        Pattern.radial(off.x, off.y, 0, r * 1.05, [(0, lc.alpha(0.32 * spec)), (0.5, lc.alpha(0.06 * spec)), (1, .clear)]).use(cr)
        cairo_new_path(cr)
        cr.circle(0, 0, r)
        cairo_fill(cr)

        // Glossy glare band, drifting with the tilt.
        let c = cos(lightAngle) * r, s = sin(lightAngle) * r
        Pattern.linear(c, s, -c, -s, [(0, .clear), (0.47 + tiltPhase * 0.6, RGBA(white: 1, 0.06 * light.intensity)),
                                      (0.53 + tiltPhase * 0.6, RGBA(white: 1, 0.02)), (1, .clear)]).use(cr)
        cairo_new_path(cr)
        cr.circle(0, 0, r)
        cairo_fill(cr)
        cairo_restore(cr)

        // Rim: a crisp lit edge toward the light, darker away from it.
        cairo_save(cr)
        cr.clipRing(r - 1.6, r)
        cr.conic(radius: r + 1, segments: 96) { a in
            let d = remainder(a - lightAngle, 2 * .pi)
            let w = exp(-(d * d) / 0.5)
            return w > 0.08 ? lc.alpha(0.95 * w * light.intensity) : RGBA(white: 0, 0.18 * (1 - w))
        }
        cairo_restore(cr)
        cr.strokeBorder(r, 0.6, RGBA(white: 0, 0.22))
        cr.strokeBorder(D * 0.18 / 2, 0.6, RGBA(white: 1, 0.3))
    }

    // MARK: scribble halo

    /// Hand-drawn loops around the disc. Their radius is the music: spectrum mapped around the ring,
    /// the raw waveform riding on the first stroke, loudness swelling the whole thing.
    private func drawHalo(_ cr: OpaquePointer, radius: Double) {
        let ink = m.dark ? RGBA(white: 0.93) : RGBA(white: 0.07)
        for k in 0..<2 {
            let (left, right) = haloStroke(k, radius: radius)
            cairo_new_path(cr)
            cairo_move_to(cr, left[0].x, left[0].y)
            for p in left.dropFirst() { cairo_line_to(cr, p.x, p.y) }
            for p in right.reversed() { cairo_line_to(cr, p.x, p.y) }
            cairo_close_path(cr)
            cr.set(ink.alpha(k == 1 ? 0.75 : 1))
            cairo_fill(cr)
        }
    }

    private func haloStroke(_ k: Int, radius r: Double) -> ([CGPoint], [CGPoint]) {
        let a = m.analyzer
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
            rad += r * 0.035 * (u - 0.5)
            var p = ((th + t * 0.12) / (2 * .pi)).truncatingRemainder(dividingBy: 1)
            if p < 0 { p += 1 }
            let mirrored = abs(p * 2 - 1)
            let s = Double(a.band(at: pow(mirrored, 1.4)))
            rad += r * (0.13 + 0.03 * kd) * s * s * (0.75 + 0.25 * sin(th * 6 + t * 2.4 + seed))
            if k == 0 { rad += r * 0.12 * Double(a.waveSample(at: u)) * sin(.pi * u) }
            rad += r * 0.05 * level + r * 0.02 * onset
            pts[i] = CGPoint(x: cos(th) * rad * squashX, y: sin(th) * rad * squashY)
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
        return (left, right)
    }

    // MARK: stash tab

    /// What's left on the screen edge when the disc is tucked away, with just enough to run the music.
    private func drawTab(_ cr: OpaquePointer) {
        let dark = m.dark
        let ink = dark ? RGBA(white: 1) : RGBA(white: 0.12)
        let w = Double(TabLayout.width), h = Double(TabLayout.height)
        let inward: Double = m.tabSide == .right ? -1 : 1
        let shift = inward * (w / 2 - Double(TabLayout.visible) / 2 - 4)
        let pressed = TabLayout.Item(rawValue: m.pressedButton ?? -1)

        // No live blur behind a layer surface, so the tab is more opaque than the macOS material.
        cr.roundedRect(-w / 2, -h / 2, w, h, Double(TabLayout.corner))
        cr.set(dark ? RGBA(0.06, 0.06, 0.08, 0.82) : RGBA(0.97, 0.973, 0.98, 0.88))
        cairo_fill(cr)
        let line = dark ? 1.0 : 2.5
        cr.roundedRect(-w / 2 + line / 2, -h / 2 + line / 2, w - line, h - line, Double(TabLayout.corner) - line / 2)
        cr.set(dark ? RGBA(white: 1, 0.16) : RGBA(white: 0.12, 0.55))
        cairo_set_line_width(cr, line)
        cairo_stroke(cr)

        cairo_translate(cr, shift, 0)
        // The record itself, spinning, as a little icon.
        cairo_save(cr)
        cairo_translate(cr, 0, Double(TabLayout.y(.disc)))
        let k = pressed == .disc ? 0.85 : 1
        cairo_scale(cr, k, k)
        cr.clipRing(9 * 0.22, 9)
        cairo_save(cr)
        cairo_rotate(cr, m.discAngle)
        cover.draw(cr, info: m.info, side: 18)
        cairo_restore(cr)
        cr.strokeBorder(9, 0.5, ink.alpha(0.25))
        cairo_restore(cr)

        glyph(cr, .back, ink, pressed)
        glyph(cr, .play, ink, pressed)
        glyph(cr, .forward, ink, pressed)
        drawText(cr, clock(m.deck.position), x: 0, y: Double(TabLayout.timeY), size: 8.5, weight: "Medium",
                 color: ink.alpha(0.6))
    }

    /// The transport symbols, drawn as shapes.
    private func glyph(_ cr: OpaquePointer, _ item: TabLayout.Item, _ ink: RGBA, _ pressed: TabLayout.Item?) {
        cairo_save(cr)
        cairo_translate(cr, 0, Double(TabLayout.y(item)))
        let s = (item == .play ? 11.0 : 9.0) / 10 * (pressed == item ? 0.8 : 1)
        cairo_scale(cr, s, s)
        cr.set(ink.alpha(item == .play ? 0.95 : 0.75))
        cairo_new_path(cr)
        func triangle(_ x: Double, pointing right: Bool, _ w: Double = 5, _ h: Double = 8) {
            let tip = right ? x + w : x - w
            cairo_move_to(cr, x, -h / 2)
            cairo_line_to(cr, tip, 0)
            cairo_line_to(cr, x, h / 2)
            cairo_close_path(cr)
        }
        switch item {
        case .play where m.deck.isPlaying:
            cr.roundedRect(-3.5, -4.5, 2.6, 9, 0.8)
            cr.roundedRect(0.9, -4.5, 2.6, 9, 0.8)
        case .play:
            triangle(-3, pointing: true, 7.5, 9)
        case .back:
            triangle(0, pointing: false)
            triangle(5, pointing: false)
        case .forward:
            triangle(0, pointing: true)
            triangle(-5, pointing: true)
        case .disc:
            break
        }
        cairo_fill(cr)
        cairo_restore(cr)
    }
}

// MARK: - the print

/// Cover art, or the warm default cover, kept as one rendered square per artwork.
final class CoverPrint {
    private var defaultCover: CairoImage?

    func draw(_ cr: OpaquePointer, info: TrackInfo, side: Double) {
        if let art = info.artwork?.cairoImage {
            art.fill(cr, side: side)
        } else {
            let img = defaultCover ?? CoverPrint.renderDefault(px: 512)
            defaultCover = img
            img?.fill(cr, side: side)
        }
    }

    /// A still frame of the sbrf shader: sunlit yellow and gold, a soft mauve fold, a violet corner, with grain.
    static func renderDefault(px: Int) -> CairoImage? {
        guard let surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, Int32(px), Int32(px)),
              let cr = cairo_create(surface) else { return nil }
        defer { cairo_destroy(cr) }
        let points: [(Double, Double)] = [
            (0, 0), (0.30, 0), (0.68, 0), (1, 0),
            (0, 0.34), (0.30, 0.36), (0.62, 0.26), (1, 0.34),
            (0, 0.66), (0.40, 0.70), (0.74, 0.58), (1, 0.70),
            (0, 1), (0.34, 1), (0.70, 1), (1, 1),
        ]
        let colors: [UInt32] = [
            0x9F7EA0, 0xCFA575, 0xFDE604, 0xFCFC00,
            0xAF8B8E, 0xDDA844, 0xFCFC00, 0xFDE604,
            0xEEB94E, 0xFDD419, 0xFCC41B, 0x9F7EA0,
            0xCFA575, 0xEEB94E, 0x8F72A0, 0x4834F3,
        ]
        let mesh = cairo_pattern_create_mesh()!
        let s = Double(px)
        for row in 0..<3 {
            for col in 0..<3 {
                let idx = [row * 4 + col, row * 4 + col + 1, (row + 1) * 4 + col + 1, (row + 1) * 4 + col]
                cairo_mesh_pattern_begin_patch(mesh)
                cairo_mesh_pattern_move_to(mesh, points[idx[0]].0 * s, points[idx[0]].1 * s)
                for i in idx.dropFirst() { cairo_mesh_pattern_line_to(mesh, points[i].0 * s, points[i].1 * s) }
                for (corner, i) in idx.enumerated() {
                    let c = RGBA(hex: colors[i])
                    cairo_mesh_pattern_set_corner_color_rgb(mesh, UInt32(corner), c.r, c.g, c.b)
                }
                cairo_mesh_pattern_end_patch(mesh)
            }
        }
        cairo_set_source(cr, mesh)
        cairo_paint(cr)
        cairo_pattern_destroy(mesh)
        // Grain: the same 2600 specks as the macOS cover, scaled to this size.
        var rng = SplitMix(seed: 42)
        let speck = s / 168
        for _ in 0..<2600 {
            let x = rng.next() * s, y = rng.next() * s
            let v = rng.next()
            cr.set(v > 0.5 ? RGBA(white: 1, 0.05) : RGBA(white: 0, 0.05))
            cairo_rectangle(cr, x, y, speck, speck)
            cairo_fill(cr)
        }
        cairo_surface_flush(surface)
        return CairoImage(surface: surface)
    }
}

/// The track title printed on the record.
enum LabelPrint {
    static func draw(_ cr: OpaquePointer, info: TrackInfo, D: Double) {
        let onArt = info.artwork?.cairoImage != nil
        drawText(cr, info.title, x: 0, y: -D * 0.30, size: D * 0.10, maxWidth: D * 0.6, minScale: 0.4,
                 color: onArt ? RGBA(white: 1, 0.62) : RGBA(hex: 0x5A3A12, 0.6))
    }
}
#endif
