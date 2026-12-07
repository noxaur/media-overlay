import Foundation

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

    /// `onData` runs on a background queue; `onExit` runs on the main queue.
    init?(_ executable: String, _ arguments: [String], onData: @escaping (Data) -> Void, onExit: @escaping () -> Void) {
        process.executableURL = URL(fileURLWithPath: executable)
        process.arguments = arguments
        let out = Pipe(), inp = Pipe()
        process.standardOutput = out
        process.standardInput = inp
        process.standardError = FileHandle.nullDevice
        process.terminationHandler = { _ in DispatchQueue.main.async(execute: onExit) }
        do { try process.run() } catch { return nil }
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

    func terminate() { if process.isRunning { process.terminate() } }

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
