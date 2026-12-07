#if canImport(CGtk)
import CGtk
import Foundation
import OverlayCore
import PlatformInterface

/// The record, shrunk into the tray: the cover keeps spinning, and a pencil ring breathes with the music.
/// The port of OverlayUI's MenubarIcon, drawn into a square pixmap for the StatusNotifierItem.
public enum TrayIcon {
    private static let cover = CoverPrint()

    public static func draw(_ m: Model, _ cr: OpaquePointer, size S: Double) {
        let opacity = m.menubarIconOpacity
        guard opacity > 0.01 else { return }
        // The tray scales the pixmap to its slot; leave room for the ring.
        let D = S * 0.70
        let ink = m.dark ? RGBA(white: 1) : RGBA(white: 0)
        let level = Double(m.analyzer.level), bass = Double(m.analyzer.bass)

        cairo_save(cr)
        cairo_translate(cr, S / 2, S / 2)
        cairo_push_group(cr)

        // A loose loop around the record, only while there is sound.
        let loop = smoothstep(0.02, 0.12, level)
        if loop > 0.01 {
            let k = S / 22
            cairo_save(cr)
            cairo_rotate(cr, -m.t * 0.9)
            cairo_scale(cr, (D + (3 + 3 * level) * k) / 2, (D + (2 + 3 * level) * k) / 2)
            cairo_new_path(cr)
            cairo_arc(cr, 0, 0, 1, 0.04 * 2 * .pi, 0.97 * 2 * .pi)
            cairo_restore(cr)
            cr.set(ink.alpha(0.85 * loop))
            cairo_set_line_width(cr, (0.7 + 0.9 * level) * k)
            cairo_set_line_cap(cr, CAIRO_LINE_CAP_ROUND)
            cairo_stroke(cr)
        }

        cairo_save(cr)
        let pump = 1 + 0.05 * bass
        cairo_scale(cr, pump, pump)
        cr.clipRing(D / 2 * 0.24, D / 2)
        cairo_save(cr)
        cairo_rotate(cr, m.discAngle)
        cover.draw(cr, info: m.info, side: D)
        cairo_restore(cr)
        cr.strokeBorder(D / 2, max(1, S / 44), ink.alpha(0.3))
        cairo_restore(cr)

        cairo_pop_group_to_source(cr)
        cairo_paint_with_alpha(cr, opacity)
        cairo_restore(cr)
    }
}
#endif
