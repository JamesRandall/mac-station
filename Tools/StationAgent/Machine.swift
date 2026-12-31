import Foundation
import StationKit

/// What agent tools and the debug adapter drive: a console of their own, or the app's.
public protocol AgentMachine: AnyObject {
    /// Uses the console between slices of emulation.
    func use<T>(_ body: @escaping (Station) throws -> T) throws -> T
    /// Runs on for up to so many emulated seconds, holding these buttons.
    /// Returns why the debugger stopped it, if it did.
    func advance(seconds: Double, input: PadState?, port: Int) throws -> [String: Any]?
    /// The console's its own to run, between calls. (An app can be paused.)
    func setRunning(_ running: Bool) throws
    var isRunning: Bool { get }
    /// Runs at its own speed for as long as `going` says (it’s asked many
    /// times a second), or until it’s stopped. Returns why the debugger did.
    func runOn(while going: () -> Bool) throws -> [String: Any]?
    /// Ends an `advance` early.
    func interrupt()
    /// Puts a disc in, or a program, as the user would.
    func open(_ path: String, restart: Bool) throws -> Any
}

/// A console without a window, which only runs when asked.
public final class HeadlessMachine: AgentMachine, @unchecked Sendable {
    private let station: Station
    private let lock = NSRecursiveLock()

    public init(bios: Data) throws { station = try Station(bios: bios) }

    public func use<T>(_ body: @escaping (Station) throws -> T) throws -> T {
        lock.lock(); defer { lock.unlock() }
        return try body(station)
    }

    /// (From another thread, to stop a long run.)
    private var interrupted = false
    public func interrupt() { interrupted = true }

    public func advance(seconds: Double, input: PadState?, port: Int) throws -> [String: Any]? {
        lock.lock(); defer { lock.unlock() }
        interrupted = false
        if let input { station.input(port: port, input) }
        defer { if let input { station.input(port: port, PadState(kind: input.kind)) } }
        let end = station.now + UInt64(max(0, seconds) * Station.hz)
        var sound = [Int16](repeating: 0, count: 8192)
        while station.now < end, !interrupted {
            let stop = station.run(cycles: min(end - station.now, 700_000))
            _ = station.takeAudio(&sound)
            if stop == .debugger { return station.object("stop_reason") }
        }
        return nil
    }

    public func runOn(while going: () -> Bool) throws -> [String: Any]? {
        var next = Date()
        while going() {
            if let why = try advance(seconds: 1 / 50.0, input: nil, port: 0) { return why }
            next += 1 / 50.0
            let wait = next.timeIntervalSinceNow
            if wait > 0 { Thread.sleep(forTimeInterval: wait) } else if wait < -0.5 { next = Date() }
        }
        return nil
    }

    public func setRunning(_ running: Bool) throws {
        if running { throw StationError("This console has no window, so it only runs while a tool runs it: use “run”.") }
    }
    public var isRunning: Bool { false }

    public func open(_ path: String, restart: Bool) throws -> Any {
        let program = isProgram(path)
        return try use { try $0.command(program ? "load_program" : "insert_disc", ["path": path, "restart": restart]) }
    }
}

public func isProgram(_ path: String) -> Bool {
    ["exe", "elf", "psexe", "ps-exe", "psx"].contains((path as NSString).pathExtension.lowercased())
}

public enum AgentPaths {
    #if os(Linux)
    /// The XDG data folder's.
    public static var supportDirectory: String {
        let data = ProcessInfo.processInfo.environment["XDG_DATA_HOME"].flatMap { $0.hasPrefix("/") ? $0 : nil } ?? NSHomeDirectory() + "/.local/share"
        return data + "/MacStation"
    }
    #else
    public static var supportDirectory: String {
        NSHomeDirectory() + "/Library/Application Support/MacStation"
    }
    #endif

    /// OpenBIOS, beside this program in the app, or in the source tree.
    public static var openBIOS: URL? {
        let exe = (Bundle.main.executableURL ?? URL(fileURLWithPath: CommandLine.arguments[0])).resolvingSymlinksInPath()
        var places = [exe.deletingLastPathComponent().deletingLastPathComponent().appendingPathComponent("Resources/openbios.bin")]
        #if os(Linux)
        // (Installed, it's in share, beside this.)
        places.append(exe.deletingLastPathComponent().appendingPathComponent("share/openbios.bin"))
        #endif
        var up = exe.deletingLastPathComponent()
        for _ in 0..<8 {
            places.append(up.appendingPathComponent("resources/openbios.bin"))
            up.deleteLastPathComponent()
        }
        return places.first { FileManager.default.fileExists(atPath: $0.path) }
    }
}
