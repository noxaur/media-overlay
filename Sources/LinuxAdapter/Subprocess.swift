import Foundation
#if canImport(Glibc)
import Glibc
#endif

/// Finds `name` on PATH.
func which(_ name: String, path: String? = ProcessInfo.processInfo.environment["PATH"]) -> String? {
    for dir in (path ?? "/usr/local/bin:/usr/bin:/bin").split(separator: ":") {
        let candidate = "\(dir)/\(name)"
        if FileManager.default.isExecutableFile(atPath: candidate) { return candidate }
    }
    return nil
}

/// A long-running child process whose stdout is read on a background thread.
/// Reading in a loop rather than with `readabilityHandler` behaves the same on Darwin and corelibs Foundation.
final class StreamingProcess {
    private let process = Process()
    private var stdin: FileHandle?

    private static let lock = NSLock()
    nonisolated(unsafe) private static var running: [ObjectIdentifier: Process] = [:]
    nonisolated(unsafe) private static var hooked = false

    /// Stops every child still running. Registered with atexit, so quitting leaves no `playerctl --follow` behind.
    static func terminateAll() {
        lock.lock()
        let all = Array(running.values)
        running = [:]
        lock.unlock()
        // SIGKILL: children can inherit a blocked SIGTERM from the Swift runtime, and readers like
        // `playerctl --follow` have nothing to clean up.
        for p in all where p.isRunning { kill(p.processIdentifier, SIGKILL) }
    }

    /// `onData` runs on a background queue; `onExit` runs on the main queue.
    init?(_ executable: String, _ arguments: [String], onData: @escaping (Data) -> Void, onExit: @escaping () -> Void) {
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        let out = Pipe(), inp = Pipe()
        process.standardOutput = out
        process.standardInput = inp
        process.standardError = FileHandle.nullDevice
        let id = ObjectIdentifier(self)
        process.terminationHandler = { _ in
            StreamingProcess.lock.lock()
            StreamingProcess.running[id] = nil
            StreamingProcess.lock.unlock()
            DispatchQueue.main.async(execute: onExit)
        }
        do { try process.run() } catch { return nil }
        Self.lock.lock()
        Self.running[ObjectIdentifier(self)] = process
        if !Self.hooked {
            Self.hooked = true
            atexit { StreamingProcess.terminateAll() }
        }
        Self.lock.unlock()
        stdin = inp.fileHandleForWriting
        let reader = out.fileHandleForReading
        DispatchQueue.global(qos: .userInteractive).async {
            while true {
                let d = reader.availableData
                if d.isEmpty { break }
                onData(d)
            }
        }
    }

    func terminate() {
        Self.lock.lock()
        Self.running[ObjectIdentifier(self)] = nil
        Self.lock.unlock()
        if process.isRunning { process.terminate() }
    }

    deinit { terminate() }
}

/// Runs a short command and ignores its output.
func runDetached(_ executable: String, _ arguments: [String]) {
    let p = Process()
    p.executableURL = URL(fileURLWithPath: executable)
    p.arguments = arguments
    p.standardOutput = FileHandle.nullDevice
    p.standardError = FileHandle.nullDevice
    try? p.run()
}

/// Runs a short command on a background queue and hands its whole output to `done` on the main queue.
func runCapturing(_ executable: String, _ arguments: [String], _ done: @escaping (Data) -> Void) {
    DispatchQueue.global(qos: .utility).async {
        let p = Process()
        p.executableURL = URL(fileURLWithPath: executable)
        p.arguments = arguments
        let out = Pipe()
        p.standardOutput = out
        p.standardError = FileHandle.nullDevice
        let data: Data
        if (try? p.run()) != nil {
            data = out.fileHandleForReading.readDataToEndOfFile()
            p.waitUntilExit()
        } else {
            data = Data()
        }
        DispatchQueue.main.async { done(data) }
    }
}

/// Splits a growing byte stream into newline-terminated lines.
struct LineBuffer {
    private var buffer = Data()
    mutating func append(_ d: Data) -> [String] {
        buffer.append(d)
        var lines: [String] = []
        while let nl = buffer.firstIndex(of: 0x0A) {
            lines.append(String(decoding: buffer[buffer.startIndex..<nl], as: UTF8.self))
            buffer = Data(buffer[(nl + 1)...])
        }
        return lines
    }
}

/// Splits playerctl output into records of `fields` separator-joined fields. A title or artist may itself contain
/// a newline, so a line with too few fields is joined with the next. An empty line between records is nil
/// (playerctl's sign that a player went away).
struct RecordFramer {
    var fields = 8
    var separator = MPRISUpdate.separator
    private var lines = LineBuffer()
    private var partial: String?

    mutating func append(_ d: Data) -> [String?] {
        var out: [String?] = []
        for line in lines.append(d) {
            if let p = partial {
                let joined = p + "\n" + line
                if joined.components(separatedBy: separator).count >= fields {
                    out.append(joined)
                    partial = nil
                } else {
                    partial = joined
                }
            } else if line.isEmpty {
                out.append(nil)
            } else if line.components(separatedBy: separator).count < fields {
                partial = line
            } else {
                out.append(line)
            }
        }
        return out
    }
}
