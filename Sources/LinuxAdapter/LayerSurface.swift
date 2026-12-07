#if canImport(CGtk)
import CGtk
import Foundation
import PlatformInterface

let debugging = ProcessInfo.processInfo.environment["MO_DEBUG"] != nil
func debugLog(_ s: @autoclosure () -> String) {
    if debugging { FileHandle.standardError.write(("media-overlay: " + s() + "\n").data(using: .utf8)!) }
}

/// Draws one frame into a Cairo context of the given size (logical pixels).
public typealias CairoDraw = (_ cr: OpaquePointer, _ width: Double, _ height: Double) -> Void

/// The overlay window on Linux: a transparent wlr-layer-shell surface with no decorations, placed with margins
/// from the top-left corner of its monitor. Off the disc, clicks fall through via an empty input region.
public final class LayerSurface: OverlaySurface {
    public weak var input: OverlayInputHandler?

    private unowned let platform: LinuxPlatform
    private let size: CGSize
    private let draw: CairoDraw
    let window: UnsafeMutablePointer<GtkWidget>
    private let area: UnsafeMutablePointer<GtkWidget>
    private var monitorName: String?
    private var origin = CGPoint.zero
    private var popover: UnsafeMutablePointer<GtkWidget>?
    private var visible = false

    /// nil when this session can't do layer-shell (X11, GNOME): the caller falls back to `terminal mode`.
    public init?(platform: LinuxPlatform, size: CGSize, draw: @escaping CairoDraw) {
        guard GtkRuntime.started, gtk_layer_is_supported() != 0 else { return nil }
        self.platform = platform
        self.size = size
        self.draw = draw

        window = gtk_window_new()
        area = gtk_drawing_area_new()
        let win = Self.asWindow(window)
        gtk_layer_init_for_window(win)
        gtk_layer_set_namespace(win, LinuxPlatform.layerNamespace)
        gtk_layer_set_layer(win, GTK_LAYER_SHELL_LAYER_TOP)
        gtk_layer_set_anchor(win, GTK_LAYER_SHELL_EDGE_TOP, 1)
        gtk_layer_set_anchor(win, GTK_LAYER_SHELL_EDGE_LEFT, 1)
        // -1: ignore other layers' exclusive zones, so margins count from the monitor's own corner.
        gtk_layer_set_exclusive_zone(win, -1)
        gtk_layer_set_keyboard_mode(win, GTK_LAYER_SHELL_KEYBOARD_MODE_ON_DEMAND)
        gtk_window_set_default_size(win, Int32(size.width), Int32(size.height))
        gtk_window_set_title(win, "Media Overlay")
        gtk_widget_add_css_class(window, "media-overlay")
        Self.installStyle()

        gtk_widget_set_size_request(area, Int32(size.width), Int32(size.height))
        gtk_window_set_child(win, area)
        let drawBox = ClosureBox<CairoDraw>(draw)
        gtk_drawing_area_set_draw_func(Self.asDrawingArea(area), { _, cr, w, h, data in
            let f: CairoDraw = unbox(data)
            if let cr { f(cr, Double(w), Double(h)) }
        }, Unmanaged.passRetained(drawBox as AnyObject).toOpaque(), { data in
            if let data { Unmanaged<AnyObject>.fromOpaque(data).release() }
        })
        installInput()
        connect(cast(window), "realize", ClosureBox<() -> Void>({ [weak self] in self?.applyInputRegion() }),
                { (_: UnsafeMutableRawPointer?, data: UnsafeMutableRawPointer?) in
                    let f: () -> Void = unbox(data)
                    f()
                } as @convention(c) (UnsafeMutableRawPointer?, UnsafeMutableRawPointer?) -> Void)
    }

    // MARK: OverlaySurface

    public var isVisible: Bool { visible }

    public var passesClicksThrough = false {
        didSet { if oldValue != passesClicksThrough { applyInputRegion() } }
    }

    public var level: SurfaceLevel = .floating {
        didSet {
            gtk_layer_set_layer(Self.asWindow(window), level == .aboveMenus ? GTK_LAYER_SHELL_LAYER_OVERLAY : GTK_LAYER_SHELL_LAYER_TOP)
        }
    }

    public var prefersDark: Bool { platform.prefersDark }

    /// `p` is the bottom-left corner in core coordinates (y up).
    public func setOrigin(_ p: CGPoint) {
        guard p != origin || monitorName == nil else { return }
        origin = p
        let space = platform.screenSpace
        // Top-left corner in Hyprland's y-down layout.
        let topLeft = space.fromCore(CGPoint(x: p.x, y: p.y + size.height))
        let center = CGPoint(x: topLeft.x + size.width / 2, y: topLeft.y + size.height / 2)
        let win = Self.asWindow(window)
        guard let mon = space.monitor(for: center, current: monitorName) else {
            gtk_layer_set_margin(win, GTK_LAYER_SHELL_EDGE_LEFT, Int32(topLeft.x))
            gtk_layer_set_margin(win, GTK_LAYER_SHELL_EDGE_TOP, Int32(topLeft.y))
            return
        }
        if mon.name != monitorName, let gdk = platform.gdkMonitor(named: mon.name) {
            monitorName = mon.name
            gtk_layer_set_monitor(win, gdk)
        }
        let f = mon.logicalFrame
        gtk_layer_set_margin(win, GTK_LAYER_SHELL_EDGE_LEFT, Int32((topLeft.x - f.minX).rounded()))
        gtk_layer_set_margin(win, GTK_LAYER_SHELL_EDGE_TOP, Int32((topLeft.y - f.minY).rounded()))
    }

    public func show() {
        visible = true
        gtk_widget_set_visible(window, 1)
    }

    public func hide() {
        visible = false
        gtk_widget_set_visible(window, 0)
    }

    public func setCursor(_ c: PointerCursor) {
        gtk_widget_set_cursor_from_name(area, c == .grabbing ? "grabbing" : "default")
    }

    /// Ask GTK for a new frame.
    public func redraw() {
        if visible { gtk_widget_queue_draw(area) }
    }

    // MARK: click-through

    private func applyInputRegion() {
        guard let native = gtk_widget_get_native(window), let surface = gtk_native_get_surface(native) else {
            debugLog("input region: no surface yet")
            return
        }
        debugLog("input region: \(passesClicksThrough ? "pass through" : "catch clicks")")
        let region: OpaquePointer?
        if !passesClicksThrough {
            var whole = cairo_rectangle_int_t(x: 0, y: 0, width: Int32(size.width), height: Int32(size.height))
            region = cairo_region_create_rectangle(&whole)
        } else if platform.tracksPointerGlobally {
            // The core watches the pointer and turns input back on over the disc.
            region = cairo_region_create()
        } else {
            // Without a global pointer we only hear about the pointer over our own input region,
            // so keep the disc itself clickable.
            region = Self.discRegion(center: CGPoint(x: size.width / 2, y: size.height / 2), radius: platform.discHitRadius)
        }
        gdk_surface_set_input_region(surface, region)
        cairo_region_destroy(region)
    }

    /// A circle as horizontal strips.
    static func discRegion(center c: CGPoint, radius r: Double) -> OpaquePointer? {
        let region = cairo_region_create()
        let step = 4.0
        var y = -r
        while y < r {
            let mid = y + step / 2
            let half = (r * r - mid * mid).squareRoot()
            var rect = cairo_rectangle_int_t(x: Int32((c.x - half).rounded()), y: Int32((c.y + y).rounded()),
                                             width: Int32((2 * half).rounded()), height: Int32(step))
            cairo_region_union_rectangle(region, &rect)
            y += step
        }
        return region
    }

    // MARK: input

    private func event(_ controller: OpaquePointer?, local x: Double, _ y: Double) -> PointerEvent {
        let state = gtk_event_controller_get_current_event_state(controller)
        let ms = gtk_event_controller_get_current_event_time(controller)
        let global = platform.pointerForEvent(local: CGPoint(x: x, y: y), surfaceTopLeftCore: CGPoint(x: origin.x, y: origin.y + size.height))
        return PointerEvent(location: global, timestamp: Double(ms) / 1000,
                            altHeld: state.rawValue & GDK_ALT_MASK.rawValue != 0)
    }

    private func installInput() {
        typealias Point2 = @convention(c) (OpaquePointer?, Double, Double, UnsafeMutableRawPointer?) -> Void
        typealias PointHandler = (OpaquePointer?, Double, Double) -> Void

        // Primary button: press, drag, release.
        let drag = gtk_gesture_drag_new()
        gtk_gesture_single_set_button(drag, 1)
        var start = CGPoint.zero
        let begin = ClosureBox<PointHandler>({ [weak self] c, x, y in
            guard let self else { return }
            start = CGPoint(x: x, y: y)
            debugLog("pointer down at \(x), \(y)")
            self.input?.pointerDown(self.event(c, local: x, y))
        })
        let update = ClosureBox<PointHandler>({ [weak self] c, dx, dy in
            guard let self else { return }
            let e = self.event(c, local: start.x + dx, start.y + dy)
            debugLog("pointer dragged to \(e.location)")
            self.input?.pointerDragged(e)
        })
        let end = ClosureBox<PointHandler>({ [weak self] c, dx, dy in
            guard let self else { return }
            let e = self.event(c, local: start.x + dx, start.y + dy)
            debugLog("pointer up at \(e.location)")
            self.input?.pointerUp(e)
        })
        let trampoline: Point2 = { c, x, y, data in
            let f: PointHandler = unbox(data)
            f(c, x, y)
        }
        connect(cast(drag), "drag-begin", begin, trampoline)
        connect(cast(drag), "drag-update", update, trampoline)
        connect(cast(drag), "drag-end", end, trampoline)
        gtk_widget_add_controller(area, drag)

        // Secondary button: the context menu.
        let click = gtk_gesture_click_new()
        gtk_gesture_single_set_button(click, 3)
        let pressed = ClosureBox<(Double, Double) -> Void>({ [weak self] x, y in self?.showMenu(at: CGPoint(x: x, y: y)) })
        connect(cast(click), "pressed", pressed, { (_: OpaquePointer?, _: Int32, x: Double, y: Double, data: UnsafeMutableRawPointer?) in
            let f: (Double, Double) -> Void = unbox(data)
            f(x, y)
        } as @convention(c) (OpaquePointer?, Int32, Double, Double, UnsafeMutableRawPointer?) -> Void)
        gtk_widget_add_controller(area, click)

        // Pointer over the window: the fallback pointer position when the compositor can't tell us.
        let motion = gtk_event_controller_motion_new()
        let moved = ClosureBox<PointHandler>({ [weak self] _, x, y in
            guard let self else { return }
            self.platform.pointerSeen(local: CGPoint(x: x, y: y), surfaceTopLeftCore: CGPoint(x: self.origin.x, y: self.origin.y + self.size.height))
        })
        connect(cast(motion), "motion", moved, trampoline)
        gtk_widget_add_controller(area, motion)

        // Wheel and touchpad.
        let scroll = gtk_event_controller_scroll_new(GTK_EVENT_CONTROLLER_SCROLL_BOTH_AXES)
        let scrolled = ClosureBox<(OpaquePointer?, Double, Double) -> Void>({ [weak self] c, dx, dy in
            let precise = gtk_event_controller_scroll_get_unit(c) == GDK_SCROLL_UNIT_SURFACE
            // GTK: positive is down/right. The core follows macOS: positive is up/left.
            self?.input?.scrolled(ScrollEvent(dx: -dx, dy: -dy, precise: precise))
        })
        connect(cast(scroll), "scroll", scrolled, { (c: OpaquePointer?, dx: Double, dy: Double, data: UnsafeMutableRawPointer?) -> Int32 in
            let f: (OpaquePointer?, Double, Double) -> Void = unbox(data)
            f(c, dx, dy)
            return 1
        } as @convention(c) (OpaquePointer?, Double, Double, UnsafeMutableRawPointer?) -> Int32)
        gtk_widget_add_controller(area, scroll)

        // Keys, once the record has been clicked (keyboard mode on-demand).
        let keys = gtk_event_controller_key_new()
        let pressedKey = ClosureBox<(UInt32) -> Bool>({ [weak self] keyval in
            guard let self, let k = Self.key(keyval) else { return false }
            return self.input?.key(k) ?? false
        })
        connect(cast(keys), "key-pressed", pressedKey, { (_: OpaquePointer?, keyval: UInt32, _: UInt32, _: UInt32, data: UnsafeMutableRawPointer?) -> Int32 in
            let f: (UInt32) -> Bool = unbox(data)
            return f(keyval) ? 1 : 0
        } as @convention(c) (OpaquePointer?, UInt32, UInt32, UInt32, UnsafeMutableRawPointer?) -> Int32)
        gtk_widget_add_controller(window, keys)
    }

    static func key(_ keyval: UInt32) -> KeyPress? {
        switch keyval {
        case 0x020: return .space          // GDK_KEY_space
        case 0xff1b: return .escape        // GDK_KEY_Escape
        case 0xff51: return .left          // GDK_KEY_Left
        case 0xff53: return .right         // GDK_KEY_Right
        default:
            let u = gdk_keyval_to_unicode(keyval)
            guard u > 0, let scalar = Unicode.Scalar(u) else { return nil }
            return .character(String(Character(scalar)))
        }
    }

    // MARK: context menu

    private func showMenu(at p: CGPoint) {
        guard let entries = input?.contextMenu(), !entries.isEmpty else { return }
        if let old = popover {
            gtk_widget_unparent(old)
            popover = nil
        }
        let pop = gtk_popover_new()!
        let box = gtk_box_new(GTK_ORIENTATION_VERTICAL, 0)!
        gtk_widget_add_css_class(box, "menu")
        let popPtr: UnsafeMutablePointer<GtkPopover> = Self.as_(pop)
        for e in entries {
            switch e.kind {
            case .separator:
                gtk_box_append(Self.as_(box), gtk_separator_new(GTK_ORIENTATION_HORIZONTAL))
            case .label:
                let l = gtk_label_new(e.title)!
                gtk_widget_add_css_class(l, "dim-label")
                gtk_label_set_xalign(OpaquePointer(l), 0)
                gtk_widget_set_margin_start(l, 10)
                gtk_widget_set_margin_end(l, 10)
                gtk_widget_set_margin_top(l, 4)
                gtk_widget_set_margin_bottom(l, 4)
                gtk_box_append(Self.as_(box), l)
            case .action(let run):
                let row = gtk_box_new(GTK_ORIENTATION_HORIZONTAL, 12)!
                let title = gtk_label_new((e.checked ? "✓ " : "") + e.title)!
                gtk_label_set_xalign(OpaquePointer(title), 0)
                gtk_widget_set_hexpand(title, 1)
                gtk_box_append(Self.as_(row), title)
                if let s = e.shortcut {
                    let hint = gtk_label_new(s == " " ? "Space" : s.uppercased())!
                    gtk_widget_add_css_class(hint, "dim-label")
                    gtk_box_append(Self.as_(row), hint)
                }
                let button = gtk_button_new()!
                gtk_button_set_child(Self.as_(button), row)
                gtk_widget_add_css_class(button, "flat")
                let clicked = ClosureBox<() -> Void>({
                    gtk_popover_popdown(popPtr)
                    run()
                })
                connect(cast(button), "clicked", clicked, { (_: OpaquePointer?, data: UnsafeMutableRawPointer?) in
                    let f: () -> Void = unbox(data)
                    f()
                } as @convention(c) (OpaquePointer?, UnsafeMutableRawPointer?) -> Void)
                gtk_box_append(Self.as_(box), button)
            }
        }
        gtk_popover_set_child(popPtr, box)
        gtk_popover_set_has_arrow(popPtr, 0)
        gtk_widget_set_parent(pop, area)
        var rect = GdkRectangle(x: Int32(p.x), y: Int32(p.y), width: 1, height: 1)
        gtk_popover_set_pointing_to(popPtr, &rect)
        gtk_popover_set_position(popPtr, GTK_POS_BOTTOM)
        // The input region must cover the menu's anchor while it is open.
        passesClicksThrough = false
        popover = pop
        gtk_popover_popup(popPtr)
    }

    // MARK: helpers

    static func as_<T>(_ w: UnsafeMutablePointer<GtkWidget>) -> UnsafeMutablePointer<T> {
        UnsafeMutableRawPointer(w).assumingMemoryBound(to: T.self)
    }

    static func asWindow(_ w: UnsafeMutablePointer<GtkWidget>) -> UnsafeMutablePointer<GtkWindow> {
        UnsafeMutableRawPointer(w).assumingMemoryBound(to: GtkWindow.self)
    }

    static func asDrawingArea(_ w: UnsafeMutablePointer<GtkWidget>) -> UnsafeMutablePointer<GtkDrawingArea> {
        UnsafeMutableRawPointer(w).assumingMemoryBound(to: GtkDrawingArea.self)
    }

    private static var styled = false
    private static func installStyle() {
        guard !styled, let display = gdk_display_get_default() else { return }
        styled = true
        let css = gtk_css_provider_new()
        gtk_css_provider_load_from_string(css, "window.media-overlay { background: transparent; box-shadow: none; }")
        gtk_style_context_add_provider_for_display(display, OpaquePointer(css), UInt32(GTK_STYLE_PROVIDER_PRIORITY_APPLICATION))
    }
}
#endif
