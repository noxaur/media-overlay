import Foundation
#if canImport(Glibc)
import Glibc
#endif
#if canImport(CoreGraphics)
import CoreGraphics
#endif

/// A monitor as Hyprland reports it, in its global layout: logical pixels, y down.
public struct HyprMonitor: Equatable, Decodable {
    public var name: String
    public var x: Double
    public var y: Double
    /// Physical pixels.
    public var width: Double
    public var height: Double
    public var scale: Double
    /// 1, 3, 5, 7 turn the output a quarter, so width and height swap.
    public var transform: Int
    /// Space other layers keep for themselves (bars, docks): left, top, right, bottom, in logical pixels.
    public var reserved: [Double]
    public var focused: Bool

    public init(name: String, x: Double, y: Double, width: Double, height: Double, scale: Double = 1,
                transform: Int = 0, reserved: [Double] = [0, 0, 0, 0], focused: Bool = false) {
        self.name = name
        self.x = x
        self.y = y
        self.width = width
        self.height = height
        self.scale = scale
        self.transform = transform
        self.reserved = reserved
        self.focused = focused
    }

    /// The monitor in the global layout, logical pixels, y down.
    public var logicalFrame: CGRect {
        let s = scale > 0 ? scale : 1
        let rotated = transform % 2 == 1
        let w = (rotated ? height : width) / s, h = (rotated ? width : height) / s
        return CGRect(x: x, y: y, width: w.rounded(), height: h.rounded())
    }

    /// Reserved space, read safely: left, top, right, bottom.
    public var insets: (left: Double, top: Double, right: Double, bottom: Double) {
        let r = reserved + [0, 0, 0, 0]
        return (r[0], r[1], r[2], r[3])
    }

    static func parse(_ json: Data) -> [HyprMonitor] {
        (try? JSONDecoder().decode([HyprMonitor].self, from: json)) ?? []
    }
}

/// Hyprland's IPC socket: one request per connection, as hyprctl does it.
public final class HyprlandIPC {
    public let socketPath: String

    /// nil when not running under Hyprland.
    public init?(env: [String: String] = ProcessInfo.processInfo.environment) {
        guard let sig = env["HYPRLAND_INSTANCE_SIGNATURE"], !sig.isEmpty else { return nil }
        let runtime = env["XDG_RUNTIME_DIR"] ?? "/run/user/\(getuid())"
        let modern = "\(runtime)/hypr/\(sig)/.socket.sock"
        let legacy = "/tmp/hypr/\(sig)/.socket.sock"
        if FileManager.default.fileExists(atPath: modern) {
            socketPath = modern
        } else if FileManager.default.fileExists(atPath: legacy) {
            socketPath = legacy
        } else {
            return nil
        }
    }

    /// Sends `command` (e.g. "j/monitors") and returns the whole reply. Gives up after `timeout` seconds.
    public func request(_ command: String, timeout: Double = 0.05) -> Data? {
        #if canImport(Glibc)
        let fd = socket(AF_UNIX, Int32(SOCK_STREAM.rawValue), 0)
        guard fd >= 0 else { return nil }
        defer { close(fd) }
        var tv = timeval(tv_sec: Int(timeout), tv_usec: Int((timeout - Double(Int(timeout))) * 1_000_000))
        setsockopt(fd, SOL_SOCKET, SO_RCVTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))
        setsockopt(fd, SOL_SOCKET, SO_SNDTIMEO, &tv, socklen_t(MemoryLayout<timeval>.size))

        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)
        let path = Array(socketPath.utf8CString)
        guard path.count <= MemoryLayout.size(ofValue: addr.sun_path) else { return nil }
        withUnsafeMutableBytes(of: &addr.sun_path) { dst in
            path.withUnsafeBytes { dst.copyMemory(from: $0) }
        }
        let ok = withUnsafePointer(to: &addr) {
            $0.withMemoryRebound(to: sockaddr.self, capacity: 1) { connect(fd, $0, socklen_t(MemoryLayout<sockaddr_un>.size)) }
        }
        guard ok == 0 else { return nil }
        let bytes = Array(command.utf8)
        guard bytes.withUnsafeBytes({ send(fd, $0.baseAddress, $0.count, 0) }) == bytes.count else { return nil }

        var reply = Data()
        var buf = [UInt8](repeating: 0, count: 8192)
        while true {
            let n = buf.withUnsafeMutableBytes { recv(fd, $0.baseAddress, $0.count, 0) }
            if n <= 0 { break }
            reply.append(contentsOf: buf[0..<n])
        }
        return reply
        #else
        return nil
        #endif
    }

    /// The pointer in the global layout (logical pixels, y down).
    public func cursorPosition() -> CGPoint? {
        guard let d = request("j/cursorpos"),
              let o = try? JSONSerialization.jsonObject(with: d) as? [String: Any],
              let x = (o["x"] as? NSNumber)?.doubleValue, let y = (o["y"] as? NSNumber)?.doubleValue else { return nil }
        return CGPoint(x: x, y: y)
    }

    public func monitors() -> [HyprMonitor] {
        request("j/monitors", timeout: 0.2).map(HyprMonitor.parse) ?? []
    }

    /// Runs Lua in a Lua-configured Hyprland (`hyprctl eval`); returns Hyprland's reply ("ok" on success).
    @discardableResult
    public func eval(_ lua: String) -> String {
        request("eval \(lua)", timeout: 0.2).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }

    /// Runs `hyprctl keyword <name> <value>`; returns Hyprland's reply ("ok" on success).
    @discardableResult
    public func keyword(_ name: String, _ value: String) -> String {
        request("keyword \(name) \(value)", timeout: 0.2).map { String(decoding: $0, as: UTF8.self) } ?? ""
    }
}

/// Turns Hyprland's y-down layout into the core's y-up screen points and back.
/// The core's origin sits at the bottom of the lowest monitor, so every y stays positive.
public struct ScreenSpace: Equatable {
    public var monitors: [HyprMonitor]
    /// The y-down coordinate that becomes y = 0.
    public let bottom: Double

    public init(monitors: [HyprMonitor]) {
        self.monitors = monitors
        bottom = monitors.map { Double($0.logicalFrame.maxY) }.max() ?? 0
    }

    public func toCore(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x, y: CGFloat(bottom) - p.y) }
    public func fromCore(_ p: CGPoint) -> CGPoint { CGPoint(x: p.x, y: CGFloat(bottom) - p.y) }

    public func toCore(_ r: CGRect) -> CGRect {
        CGRect(x: r.minX, y: CGFloat(bottom) - r.maxY, width: r.width, height: r.height)
    }

    public struct Screen: Equatable {
        public var monitor: HyprMonitor
        /// Core coordinates (y up).
        public var frame: CGRect
        public var visible: CGRect
        /// Bottom edge of a bar along the top, in core coordinates.
        public var barBottom: CGFloat?
    }

    /// Bars and docks shrink the visible frame; a bar along the top becomes the menu bar.
    public var screens: [Screen] {
        monitors.map { m in
            let f = m.logicalFrame
            let i = m.insets
            let visible = CGRect(x: f.minX + i.left, y: f.minY + i.top,
                                 width: max(0, f.width - i.left - i.right), height: max(0, f.height - i.top - i.bottom))
            let barBottom: CGFloat? = i.top > 0 ? CGFloat(bottom) - (f.minY + i.top) : nil
            return Screen(monitor: m, frame: toCore(f), visible: toCore(visible), barBottom: barBottom)
        }
    }

    /// The monitor holding the y-down point `p`, or the nearest.
    public func monitor(containing p: CGPoint) -> HyprMonitor? {
        if let m = monitors.first(where: { $0.logicalFrame.contains(p) }) { return m }
        return monitors.min { a, b in
            let fa = a.logicalFrame, fb = b.logicalFrame
            return hypot(fa.midX - p.x, fa.midY - p.y) < hypot(fb.midX - p.x, fb.midY - p.y)
        }
    }

    /// The monitor a layer surface centred on `center` (y down) should be on. A layer surface shows on one output
    /// only, so stay on `current` until the centre is more than `margin` inside another: a record tucked into an
    /// edge shared with a neighbouring monitor then stays on its own side.
    public func monitor(for center: CGPoint, current: String?, margin: Double = 160) -> HyprMonitor? {
        let candidate = monitor(containing: center)
        guard let current, let mine = monitors.first(where: { $0.name == current }), candidate?.name != current else {
            return candidate
        }
        let f = mine.logicalFrame
        let outside = max(f.minX - center.x, 0, center.x - f.maxX) + max(f.minY - center.y, 0, center.y - f.maxY)
        return outside > margin ? candidate : mine
    }
}
