import Foundation
import Observation
import StationKit

/// What Settings remembers.
@MainActor @Observable
final class AppSettings {
    static let shared = AppSettings()
    /// Self-tests keep their settings (and files) apart from the user's.
    nonisolated static let selfTestFolder: URL? = ProcessInfo.processInfo.environment["MACSTATION_SELFTEST"].map { URL(fileURLWithPath: $0) }
    nonisolated static var isSelfTest: Bool { selfTestFolder != nil }
    nonisolated(unsafe) static let store: UserDefaults = {
        #if os(Linux)
        guard isSelfTest else { return KeptDefaults(suiteName: nil)! }
        #else
        guard isSelfTest else { return .standard }
        #endif
        let d = UserDefaults(suiteName: "com.accidentalfish.macstation.selftest")!
        d.removePersistentDomain(forName: "com.accidentalfish.macstation.selftest")
        return d
    }()
    /// Application Support/MacStation.
    nonisolated static let folder: URL = {
        let base = selfTestFolder?.appendingPathComponent("Support")
            ?? URL.applicationSupportDirectory.appendingPathComponent("MacStation")
        try? FileManager.default.createDirectory(at: base, withIntermediateDirectories: true)
        return base
    }()
    nonisolated static func folder(_ name: String) -> URL {
        let u = folder.appendingPathComponent(name)
        try? FileManager.default.createDirectory(at: u, withIntermediateDirectories: true)
        return u
    }

    private static func get<T>(_ key: String, _ or: T) -> T { store.object(forKey: key) as? T ?? or }
    private static func set(_ key: String, _ v: Any?) { store.set(v, forKey: key) }

    var displayStyle = DisplayStyle(rawValue: get("displayStyle", "")) ?? .crt { didSet { Self.set("displayStyle", displayStyle.rawValue) } }
    var widescreen = get("widescreen", false) { didSet { Self.set("widescreen", widescreen) } }
    var volume = get("volume", 0.8) { didSet { Self.set("volume", volume) } }
    var muted = get("muted", false) { didSet { Self.set("muted", muted) } }
    var fastBoot = get("fastBoot", true) { didSet { Self.set("fastBoot", fastBoot) } }
    /// Times the real drive's speed.
    var discSpeed = get("discSpeed", 1) { didSet { Self.set("discSpeed", discSpeed) } }
    var rewindEnabled = get("rewind", true) { didSet { Self.set("rewind", rewindEnabled) } }
    var pauseInBackground = get("pauseInBackground", false) { didSet { Self.set("pauseInBackground", pauseInBackground) } }
    var servesAgents = get("servesAgents", true) { didSet { Self.set("servesAgents", servesAgents) } }
    /// A BIOS file's name in the BIOS folder; empty is OpenBIOS.
    var bios = get("bios", "") { didSet { Self.set("bios", bios) } }
    var padKinds: [PadKind] = [PadKind(rawValue: UInt8(get("pad0", 2))) ?? .dualShock, PadKind(rawValue: UInt8(get("pad1", 0))) ?? .none] {
        didSet { Self.set("pad0", Int(padKinds[0].rawValue)); Self.set("pad1", Int(padKinds[1].rawValue)) }
    }
    var recentDiscs: [String] = get("recentDiscs", []) { didSet { Self.set("recentDiscs", recentDiscs) } }
    /// Each game has its own memory card in slot 1; otherwise they share.
    var cardPerGame = get("cardPerGame", false) { didSet { Self.set("cardPerGame", cardPerGame) } }
    var keyMap: [UInt16: KeyAction] = KeyAction.load() { didSet { KeyAction.save(keyMap) } }

    func remember(_ disc: URL) {
        recentDiscs = Array(([disc.path] + recentDiscs.filter { $0 != disc.path }).prefix(12))
    }

    // MARK: BIOSes

    static var biosFolder: URL { folder("BIOS") }
    nonisolated static var openBIOS: URL? {
        #if os(Linux)
        Files.shared("openbios.bin", source: "resources/openbios.bin")
        #else
        Bundle.main.url(forResource: "openbios", withExtension: "bin")
        #endif
    }
    struct BIOS: Identifiable, Hashable { let file: String, name: String; var id: String { file } }
    var bioses: [BIOS] {
        let files = (try? FileManager.default.contentsOfDirectory(at: Self.biosFolder, includingPropertiesForKeys: nil)) ?? []
        return files.compactMap { u in
            guard let r = try? Station.command("bios", ["path": u.path]) as? [String: Any], r["valid"] as? Bool == true else { return nil }
            return BIOS(file: u.lastPathComponent, name: r["name"] as? String ?? u.lastPathComponent)
        }.sorted { $0.name < $1.name }
    }
    func addBIOS(_ u: URL) throws {
        let r = try Station.command("bios", ["path": u.path]) as? [String: Any]
        guard r?["valid"] as? Bool == true else { throw StationError("“\(u.lastPathComponent)” isn’t a PlayStation BIOS: they’re exactly 512K.") }
        let to = Self.biosFolder.appendingPathComponent(u.lastPathComponent)
        if to.standardizedFileURL != u.standardizedFileURL {
            try? FileManager.default.removeItem(at: to)
            try FileManager.default.copyItem(at: u, to: to)
        }
        bios = u.lastPathComponent
    }
    func biosData() throws -> Data {
        if !bios.isEmpty, let d = try? Data(contentsOf: Self.biosFolder.appendingPathComponent(bios)) { return d }
        guard let u = Self.openBIOS else { throw StationError("OpenBIOS is missing from the app: please reinstall MacStation.") }
        return try Data(contentsOf: u)
    }
}

enum DisplayStyle: String, CaseIterable, Identifiable {
    case sharp, smooth, crt
    var id: Self { self }
    var name: String {
        switch self {
        case .sharp: "Sharp Pixels"
        case .smooth: "Smooth"
        case .crt: "CRT"
        }
    }
}
