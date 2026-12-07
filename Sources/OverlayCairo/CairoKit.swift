#if canImport(CGtk)
import CGtk
import Foundation
import PlatformInterface

/// Small Cairo and Pango helpers for the Linux presentation layer.
struct RGBA {
    var r, g, b, a: Double
    init(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) { self.r = r; self.g = g; self.b = b; self.a = a }
    init(white w: Double, _ a: Double = 1) { self.init(w, w, w, a) }
    init(hex v: UInt32, _ a: Double = 1) {
        self.init(Double((v >> 16) & 0xFF) / 255, Double((v >> 8) & 0xFF) / 255, Double(v & 0xFF) / 255, a)
    }
    init(_ v: SIMD3<Double>, _ a: Double = 1) { self.init(v.x, v.y, v.z, a) }
    func alpha(_ k: Double) -> RGBA { RGBA(r, g, b, a * k) }
    static let clear = RGBA(0, 0, 0, 0)

    /// HSB to RGB, as SwiftUI's Color(hue:saturation:brightness:).
    static func hsb(_ h: Double, _ s: Double, _ v: Double, _ a: Double = 1) -> RGBA {
        let i = Int(floor(h * 6)) % 6, f = h * 6 - floor(h * 6)
        let p = v * (1 - s), q = v * (1 - f * s), t = v * (1 - (1 - f) * s)
        switch (i + 6) % 6 {
        case 0: return RGBA(v, t, p, a)
        case 1: return RGBA(q, v, p, a)
        case 2: return RGBA(p, v, t, a)
        case 3: return RGBA(p, q, v, a)
        case 4: return RGBA(t, p, v, a)
        default: return RGBA(v, p, q, a)
        }
    }
}

extension OpaquePointer {
    // cairo_t helpers, so drawing code reads like drawing code.
    func set(_ c: RGBA) { cairo_set_source_rgba(self, c.r, c.g, c.b, c.a) }
    func circle(_ x: Double, _ y: Double, _ r: Double) {
        cairo_new_sub_path(self)
        cairo_arc(self, x, y, max(0, r), 0, 2 * .pi)
        cairo_close_path(self)
    }
    func fillCircle(_ x: Double, _ y: Double, _ r: Double, _ c: RGBA) {
        cairo_new_path(self)
        circle(x, y, r)
        set(c)
        cairo_fill(self)
    }
    /// SwiftUI's strokeBorder: a stroke that stays inside the circle of radius `r`.
    func strokeBorder(_ r: Double, _ width: Double, _ c: RGBA) {
        cairo_new_path(self)
        circle(0, 0, r - width / 2)
        set(c)
        cairo_set_line_width(self, width)
        cairo_stroke(self)
    }
    /// Clip to the ring between `inner` and `outer` around the origin.
    func clipRing(_ inner: Double, _ outer: Double) {
        cairo_new_path(self)
        circle(0, 0, outer)
        if inner > 0 { circle(0, 0, inner) }
        cairo_set_fill_rule(self, CAIRO_FILL_RULE_EVEN_ODD)
        cairo_clip(self)
        cairo_set_fill_rule(self, CAIRO_FILL_RULE_WINDING)
    }
    /// An angular (conic) gradient around the origin out to `radius`, as thin wedges.
    /// `color(a)` is the colour at angle `a` (radians, clockwise from +x, y down).
    func conic(radius: Double, segments: Int = 120, _ color: (Double) -> RGBA) {
        cairo_save(self)
        cairo_set_antialias(self, CAIRO_ANTIALIAS_NONE)
        let step = 2 * Double.pi / Double(segments)
        for i in 0..<segments {
            let a0 = Double(i) * step
            cairo_new_path(self)
            cairo_move_to(self, 0, 0)
            cairo_arc(self, 0, 0, radius, a0 - 0.004, a0 + step + 0.004)
            cairo_close_path(self)
            set(color(a0 + step / 2))
            cairo_fill(self)
        }
        cairo_restore(self)
    }
    func roundedRect(_ x: Double, _ y: Double, _ w: Double, _ h: Double, _ r: Double) {
        cairo_new_sub_path(self)
        cairo_arc(self, x + w - r, y + r, r, -.pi / 2, 0)
        cairo_arc(self, x + w - r, y + h - r, r, 0, .pi / 2)
        cairo_arc(self, x + r, y + h - r, r, .pi / 2, .pi)
        cairo_arc(self, x + r, y + r, r, .pi, 3 * .pi / 2)
        cairo_close_path(self)
    }
}

/// A gradient pattern, freed when it goes away.
final class Pattern {
    let p: OpaquePointer
    private init(_ p: OpaquePointer) { self.p = p }
    deinit { cairo_pattern_destroy(p) }

    static func linear(_ x0: Double, _ y0: Double, _ x1: Double, _ y1: Double, _ stops: [(Double, RGBA)]) -> Pattern {
        let p = Pattern(cairo_pattern_create_linear(x0, y0, x1, y1))
        p.add(stops)
        return p
    }
    static func radial(_ cx: Double, _ cy: Double, _ r0: Double, _ r1: Double, _ stops: [(Double, RGBA)]) -> Pattern {
        let p = Pattern(cairo_pattern_create_radial(cx, cy, r0, cx, cy, r1))
        p.add(stops)
        return p
    }
    private func add(_ stops: [(Double, RGBA)]) {
        for (o, c) in stops { cairo_pattern_add_color_stop_rgba(p, min(1, max(0, o)), c.r, c.g, c.b, c.a) }
    }
    func use(_ cr: OpaquePointer) { cairo_set_source(cr, p) }
}

/// A Cairo image surface, freed when it goes away. Kept on `Artwork.decoded`.
final class CairoImage {
    let surface: OpaquePointer
    let width: Int, height: Int
    init(surface: OpaquePointer) {
        self.surface = surface
        width = Int(cairo_image_surface_get_width(surface))
        height = Int(cairo_image_surface_get_height(surface))
    }
    deinit { cairo_surface_destroy(surface) }

    /// Decodes PNG, JPEG, WebP… with GdkPixbuf into premultiplied ARGB.
    static func decode(_ data: Data) -> CairoImage? {
        guard let loader = gdk_pixbuf_loader_new() else { return nil }
        defer { g_object_unref(UnsafeMutableRawPointer(loader)) }
        let ok = data.withUnsafeBytes { raw -> Bool in
            guard let base = raw.bindMemory(to: UInt8.self).baseAddress else { return false }
            return gdk_pixbuf_loader_write(loader, base, gsize(raw.count), nil) != 0
        }
        gdk_pixbuf_loader_close(loader, nil)
        guard ok, let pixbuf = gdk_pixbuf_loader_get_pixbuf(loader) else { return nil }
        let w = Int(gdk_pixbuf_get_width(pixbuf)), h = Int(gdk_pixbuf_get_height(pixbuf))
        let channels = Int(gdk_pixbuf_get_n_channels(pixbuf)), stride = Int(gdk_pixbuf_get_rowstride(pixbuf))
        guard w > 0, h > 0, channels >= 3, let src = gdk_pixbuf_get_pixels(pixbuf),
              let surface = cairo_image_surface_create(CAIRO_FORMAT_ARGB32, Int32(w), Int32(h)) else { return nil }
        // Cairo hands back an error surface with no pixels for images it can't hold (over 32767 px a side).
        guard cairo_surface_status(surface) == CAIRO_STATUS_SUCCESS, let dst = cairo_image_surface_get_data(surface) else {
            cairo_surface_destroy(surface)
            return nil
        }
        cairo_surface_flush(surface)
        let dstStride = Int(cairo_image_surface_get_stride(surface))
        for y in 0..<h {
            let row = dst.advanced(by: y * dstStride).withMemoryRebound(to: UInt32.self, capacity: w) { $0 }
            for x in 0..<w {
                let p = src.advanced(by: y * stride + x * channels)
                let a = channels == 4 ? UInt32(p[3]) : 255
                let r = UInt32(p[0]) * a / 255, g = UInt32(p[1]) * a / 255, b = UInt32(p[2]) * a / 255
                row[x] = a << 24 | r << 16 | g << 8 | b
            }
        }
        cairo_surface_mark_dirty(surface)
        return CairoImage(surface: surface)
    }

    /// Draws the image scaled to fill a `side`×`side` square centred on the origin.
    func fill(_ cr: OpaquePointer, side: Double) {
        let k = side / Double(min(width, height))
        cairo_save(cr)
        cairo_scale(cr, k, k)
        cairo_set_source_surface(cr, surface, -Double(width) / 2, -Double(height) / 2)
        cairo_pattern_set_filter(cairo_get_source(cr), CAIRO_FILTER_GOOD)
        cairo_paint(cr)
        cairo_restore(cr)
    }
}

/// One line of text drawn with Pango, centred on (x, y).
func drawText(_ cr: OpaquePointer, _ text: String, x: Double, y: Double, size: Double, weight: String = "Bold",
              family: String = "Sans", maxWidth: Double? = nil, minScale: Double = 1, color: RGBA) {
    guard !text.isEmpty, let layout = pango_cairo_create_layout(cr) else { return }
    defer { g_object_unref(UnsafeMutableRawPointer(layout)) }
    pango_layout_set_text(layout, text, -1)
    var scale = 1.0
    var w: Int32 = 0, h: Int32 = 0
    func apply() {
        let desc = pango_font_description_from_string("\(family) \(weight)")
        pango_font_description_set_absolute_size(desc, size * scale * 1024)
        pango_layout_set_font_description(layout, desc)
        pango_font_description_free(desc)
        pango_layout_get_pixel_size(layout, &w, &h)
    }
    apply()
    if let maxWidth, Double(w) > maxWidth {
        // Shrink to fit, like SwiftUI's minimumScaleFactor, then cut with an ellipsis.
        scale = max(minScale, maxWidth / Double(w))
        apply()
        if Double(w) > maxWidth {
            pango_layout_set_width(layout, Int32(maxWidth * 1024))
            pango_layout_set_ellipsize(layout, PANGO_ELLIPSIZE_END)
            pango_layout_get_pixel_size(layout, &w, &h)
        }
    }
    cr.set(color)
    cairo_move_to(cr, x - Double(w) / 2, y - Double(h) / 2)
    pango_cairo_show_layout(cr, layout)
}

/// Marks artwork GdkPixbuf or Cairo couldn't take, so it isn't decoded again on every frame.
final class UndecodableArtwork {}

extension Artwork {
    /// Decoded once, then kept on the artwork.
    var cairoImage: CairoImage? {
        if let img = decoded as? CairoImage { return img }
        if decoded is UndecodableArtwork { return nil }
        let img = CairoImage.decode(data)
        decoded = img ?? UndecodableArtwork()
        return img
    }
}
#endif
