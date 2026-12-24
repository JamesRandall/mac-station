import CStation
import Foundation

public struct StationError: LocalizedError, Sendable {
    public let message: String
    public init(_ message: String) { self.message = message }
    public var errorDescription: String? { message }
}

public struct Picture: Sendable {
    public var width = 320, height = 240
    /// RGBA, a byte each.
    public var pixels = [UInt32](repeating: 0xFF00_0000, count: 320 * 240)
    public var number: UInt64 = 0
    public init() {}
}

public enum PadKind: UInt8, CaseIterable, Sendable, Codable { case none, digital, dualShock }

/// A controller's buttons, as the core numbers them.
public struct PadButtons: OptionSet, Sendable, Hashable, Codable {
    public let rawValue: UInt16
    public init(rawValue: UInt16) { self.rawValue = rawValue }
    public static let names = ["select", "l3", "r3", "start", "up", "right", "down", "left", "l2", "r2", "l1", "r1", "triangle", "circle", "cross", "square"]
    public init?(name: String) {
        guard let i = Self.names.firstIndex(of: name.lowercased() == "x" ? "cross" : name.lowercased()) else { return nil }
        self.init(rawValue: 1 << UInt16(i))
    }
    public static let select = PadButtons(rawValue: 1), l3 = PadButtons(rawValue: 2), r3 = PadButtons(rawValue: 4), start = PadButtons(rawValue: 8)
    public static let up = PadButtons(rawValue: 0x10), right = PadButtons(rawValue: 0x20), down = PadButtons(rawValue: 0x40), left = PadButtons(rawValue: 0x80)
    public static let l2 = PadButtons(rawValue: 0x100), r2 = PadButtons(rawValue: 0x200), l1 = PadButtons(rawValue: 0x400), r1 = PadButtons(rawValue: 0x800)
    public static let triangle = PadButtons(rawValue: 0x1000), circle = PadButtons(rawValue: 0x2000), cross = PadButtons(rawValue: 0x4000), square = PadButtons(rawValue: 0x8000)
}

public struct PadState: Sendable, Equatable {
    public var kind = PadKind.dualShock
    public var buttons: PadButtons = []
    /// Right X, right Y, left X, left Y: 128 is the middle.
    public var sticks: [UInt8] = [128, 128, 128, 128]
    public init(kind: PadKind = .dualShock, buttons: PadButtons = [], sticks: [UInt8] = [128, 128, 128, 128]) {
        self.kind = kind; self.buttons = buttons; self.sticks = sticks
    }
}

/// A console: the Rust core's session. Not thread-safe: use it from one thread at a time.
public final class Station: @unchecked Sendable {
    public enum Stop: Int32 { case ran, frame, debugger }
    public static let hz = Double(STATION_HZ)
    public static let cardSize = Int(STATION_CARD_SIZE)
    public static let thumbnailSize = (width: Int(STATION_THUMB_WIDTH), height: Int(STATION_THUMB_HEIGHT))

    private let s: OpaquePointer

    public init(bios: Data) throws {
        var error: UnsafeMutablePointer<CChar>?
        let made = bios.withUnsafeBytes { station_new($0.bindMemory(to: UInt8.self).baseAddress, $0.count, &error) }
        guard let made else { throw StationError(Self.take(error) ?? "The console couldn’t start.") }
        s = made
    }

    deinit { station_free(s) }

    private static func take(_ p: UnsafeMutablePointer<CChar>?) -> String? {
        guard let p else { return nil }
        defer { station_string_free(p) }
        return String(cString: p)
    }

    public func run(cycles: UInt64) -> Stop { Stop(rawValue: station_run(s, cycles)) ?? .ran }
    public var now: UInt64 { station_now(s) }
    public var refreshRate: Double { station_refresh_rate(s) }

    public func picture() -> Picture {
        var p = Picture(), w: UInt32 = 0, h: UInt32 = 0
        guard let px = station_frame(s, &w, &h, &p.number), w > 0, h > 0 else { return p }
        p.width = Int(w); p.height = Int(h)
        p.pixels = Array(UnsafeBufferPointer(start: px, count: p.width * p.height))
        return p
    }

    public func takeAudio(_ buffer: inout [Int16]) -> Int {
        buffer.withUnsafeMutableBufferPointer { station_audio(s, $0.baseAddress, $0.count) }
    }

    public func input(port: Int, _ p: PadState) {
        p.sticks.withUnsafeBufferPointer { station_input(s, UInt32(port), p.kind.rawValue, p.buttons.rawValue, $0.baseAddress) }
    }
    /// The small motor and the large, 0 to 255.
    public func rumble(port: Int) -> (small: UInt8, large: UInt8) {
        let r = station_rumble(s, UInt32(port))
        return (UInt8(r & 255), UInt8(r >> 8 & 255))
    }
    /// Seeking, reading or playing.
    public var driveBusy: Bool { (1...3).contains(station_drive(s)) }

    // MARK: Commands

    private static func command(_ s: OpaquePointer?, _ name: String, _ arguments: [String: Any]) throws -> Any {
        let json = try JSONSerialization.data(withJSONObject: arguments)
        let reply = take(station_command(s, name, String(decoding: json, as: UTF8.self))) ?? "{}"
        let r = try JSONSerialization.jsonObject(with: Data(reply.utf8)) as? [String: Any] ?? [:]
        if let e = r["error"] as? String { throw StationError(e) }
        return r["ok"] ?? NSNull()
    }

    @discardableResult
    public func command(_ name: String, _ arguments: [String: Any] = [:]) throws -> Any { try Self.command(s, name, arguments) }
    public func object(_ name: String, _ arguments: [String: Any] = [:]) -> [String: Any] {
        (try? command(name, arguments)) as? [String: Any] ?? [:]
    }
    public func list(_ name: String, _ arguments: [String: Any] = [:]) -> [[String: Any]] {
        (try? command(name, arguments)) as? [[String: Any]] ?? []
    }
    /// The few commands that don't need a console: "disc", "disc_files", "extract", "bios", "card", "new_card".
    @discardableResult
    public static func command(_ name: String, _ arguments: [String: Any] = [:]) throws -> Any { try command(nil, name, arguments) }

    public func peek(_ address: UInt32, _ count: Int) -> [UInt8] {
        var b = [UInt8](repeating: 0, count: count)
        station_peek(s, address, &b, count)
        return b
    }
    @discardableResult
    public func poke(_ address: UInt32, _ bytes: [UInt8]) -> Bool { station_poke(s, address, bytes, bytes.count) }

    /// Video memory, 1024 x 512, RGBA.
    public func vram() -> [UInt32] {
        var p = [UInt32](repeating: 0, count: 1024 * 512)
        station_vram(s, &p)
        return p
    }

    /// The same, as the console keeps it.
    public func rawVRAM() -> [UInt16] {
        var p = [UInt16](repeating: 0, count: 1024 * 512)
        station_vram_raw(s, &p)
        return p
    }

    // MARK: States and cards

    public func saveState() -> Data {
        var n = 0
        guard let p = station_save_state(s, &n) else { return Data() }
        defer { station_bytes_free(p, n) }
        return Data(bytes: p, count: n)
    }
    public func loadState(_ d: Data) throws {
        let e = d.withUnsafeBytes { station_load_state(s, $0.bindMemory(to: UInt8.self).baseAddress, $0.count) }
        if let e = Self.take(e) { throw StationError(e) }
    }

    /// Nil takes the card out.
    @discardableResult
    public func insertCard(_ slot: Int, _ data: Data?) -> Bool {
        (data ?? Data()).withUnsafeBytes { station_insert_card(s, UInt32(slot), $0.bindMemory(to: UInt8.self).baseAddress, $0.count) }
    }
    public func cardWrites(_ slot: Int) -> UInt64 { station_card_writes(s, UInt32(slot)) }
    public func card(_ slot: Int) -> Data? {
        var d = Data(count: Self.cardSize)
        let ok = d.withUnsafeMutableBytes { station_card(s, UInt32(slot), $0.bindMemory(to: UInt8.self).baseAddress) }
        return ok ? d : nil
    }

    public func thumbnail(_ index: Int) -> (at: UInt64, pixels: [UInt32]) {
        var p = [UInt32](repeating: 0, count: Self.thumbnailSize.width * Self.thumbnailSize.height)
        return (station_thumbnail(s, index, &p), p)
    }
}
