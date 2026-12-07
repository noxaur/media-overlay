#if canImport(CGtk)
import CGtk
import Foundation
#if canImport(Glibc)
import Glibc
#endif

// libdispatch's hooks for running the main queue inside someone else's event loop (CFRunLoop uses them too).
@_silgen_name("_dispatch_get_main_queue_handle_4CF")
private func dispatchMainQueueHandle() -> Int32
@_silgen_name("_dispatch_main_queue_callback_4CF")
private func dispatchMainQueueCallback(_ msg: UnsafeMutableRawPointer?)

/// GTK on the main thread, with `DispatchQueue.main` drained from GLib's main loop,
/// so code that posts to the main queue (MPRIS, audio, timers) keeps working while GTK runs.
public enum GtkRuntime {
    private static var loop: OpaquePointer?
    public private(set) static var started = false

    /// Initialises GTK. False when there is no display to connect to.
    public static func start() -> Bool {
        if started { return true }
        guard gtk_init_check() != 0 else { return false }
        started = true
        // Wake GLib whenever something lands on the main queue.
        let fd = dispatchMainQueueHandle()
        if fd >= 0 {
            let channel = g_io_channel_unix_new(fd)
            g_io_add_watch(channel, GIOCondition(rawValue: G_IO_IN.rawValue), { _, _, _ in
                var value: UInt64 = 0
                _ = read(dispatchMainQueueHandle(), &value, 8)   // eventfd: clear it, nonblocking
                dispatchMainQueueCallback(nil)
                return 1
            }, nil)
            g_io_channel_unref(channel)
        }
        return true
    }

    /// Runs GLib's main loop until `quit()`.
    public static func run() -> Never {
        let l = g_main_loop_new(nil, 0)
        loop = l
        // Anything queued before the loop started.
        DispatchQueue.main.async {}
        g_main_loop_run(l)
        exit(0)
    }

    public static func quit() {
        if let loop { g_main_loop_quit(loop) } else { exit(0) }
    }
}

// MARK: signals with Swift closures

final class ClosureBox<T> {
    let fn: T
    init(_ fn: T) { self.fn = fn }
}

private let releaseBox: GClosureNotify = { data, _ in
    if let data { Unmanaged<AnyObject>.fromOpaque(data).release() }
}

/// Connects a C callback whose user data is `box`, retained until the handler is disconnected.
@discardableResult
func connect<C>(_ instance: UnsafeMutableRawPointer, _ signal: String, _ box: AnyObject, _ callback: C) -> UInt {
    let data = Unmanaged.passRetained(box).toOpaque()
    return UInt(g_signal_connect_data(instance, signal, unsafeBitCast(callback, to: GCallback.self), data, releaseBox,
                                      GConnectFlags(rawValue: 0)))
}

func cast<T>(_ p: UnsafeMutablePointer<T>?) -> UnsafeMutableRawPointer { UnsafeMutableRawPointer(p!) }
func cast(_ p: OpaquePointer?) -> UnsafeMutableRawPointer { UnsafeMutableRawPointer(p!) }

func unbox<T>(_ data: UnsafeMutableRawPointer?) -> T {
    (Unmanaged<AnyObject>.fromOpaque(data!).takeUnretainedValue() as! ClosureBox<T>).fn
}

/// Calls `fn` every `ms` milliseconds on the main loop while it returns true.
@discardableResult
func glibTimeout(_ ms: UInt32, _ fn: @escaping () -> Bool) -> UInt32 {
    let box = ClosureBox<() -> Bool>(fn)
    return g_timeout_add_full(G_PRIORITY_DEFAULT, ms, { data in
        let f: () -> Bool = unbox(data)
        return f() ? 1 : 0
    }, Unmanaged.passRetained(box as AnyObject).toOpaque(), { data in
        if let data { Unmanaged<AnyObject>.fromOpaque(data).release() }
    })
}
#endif
