import AppKit
import StationKit
import SwiftUI

/// A disc image of the user's own.
struct Game: Identifiable, Codable, Equatable {
    var id = UUID()
    var path: String
    var title: String
    var serial: String?
    var region = ""
    var added = Date()
    var lastPlayed: Date?
    var url: URL { URL(fileURLWithPath: path) }
    var exists: Bool { FileManager.default.fileExists(atPath: path) }
    var info: Machine.DiscInfo { Machine.DiscInfo(url: url, serial: serial, region: region) }
    var classic: Classic? { Classic.matching(serial: serial, title: title) }
}

/// The user's games. It only knows about discs they've shown it: nothing's
/// downloaded.
@MainActor @Observable
final class GameLibrary {
    static let shared = GameLibrary()
    private(set) var games: [Game] = []
    private(set) var adding = false
    @ObservationIgnored private let file = AppSettings.folder.appendingPathComponent("Library.json")
    @ObservationIgnored private let covers = AppSettings.folder("Covers")
    @ObservationIgnored private var coverCache: [UUID: NSImage] = [:]

    init() {
        if let d = try? Data(contentsOf: file), let g = try? JSONDecoder().decode([Game].self, from: d) { games = g }
    }
    private func save() { try? JSONEncoder().encode(games).write(to: file, options: .atomic) }

    /// "Ridge Racer (Europe) (Disc 1)" is Ridge Racer (Disc 1).
    nonisolated static func tidy(_ name: String) -> String {
        var s = name.replacingOccurrences(of: "_", with: " ")
        let disc = s.range(of: #"\((disc|disk|cd) ?\d+\)"#, options: [.regularExpression, .caseInsensitive]).map { String(s[$0]) }
        s = s.replacingOccurrences(of: #"\s*[\(\[][^\)\]]*[\)\]]"#, with: "", options: .regularExpression)
        // "Legend, The" is The Legend.
        s = s.replacingOccurrences(of: #"^(.*), (The|A|An)\b(.*)$"#, with: "$2 $1$3", options: .regularExpression)
        if s == s.lowercased(), !s.contains(" ") { s = s.replacingOccurrences(of: "-", with: " ") }
        if s == s.lowercased() { s = s.capitalized }
        s = s.trimmingCharacters(in: .whitespaces)
        return (s.isEmpty ? name : s) + (disc.map { " " + $0 } ?? "")
    }

    nonisolated private static func read(_ u: URL) -> Game? {
        guard let d = try? Station.command("disc", ["path": u.path]) as? [String: Any] else { return nil }
        let serial = d["serial"] as? String
        var title = tidy(u.deletingPathExtension().lastPathComponent)
        if let c = Classic.all.first(where: { $0.serials.contains(serial ?? "-") }), !title.contains("(Disc") { title = c.title }
        return Game(path: u.path, title: title, serial: serial, region: d["region"] as? String ?? "")
    }

    nonisolated private static func discs(in urls: [URL]) -> [URL] {
        var found: [URL] = []
        for u in urls {
            var dir: ObjCBool = false
            guard FileManager.default.fileExists(atPath: u.path, isDirectory: &dir) else { continue }
            if dir.boolValue {
                let e = FileManager.default.enumerator(at: u, includingPropertiesForKeys: nil, options: [.skipsHiddenFiles, .skipsPackageDescendants])
                while let f = e?.nextObject() as? URL { found.append(f) }
            } else { found.append(u) }
        }
        // A cue sheet speaks for its bins, and a ccd for its img.
        let sheets = Set(found.filter { ["cue", "ccd"].contains($0.pathExtension.lowercased()) }.map { $0.deletingLastPathComponent().path })
        return found.filter {
            let e = $0.pathExtension.lowercased()
            return ["cue", "ccd", "chd", "iso"].contains(e) || ["bin", "img"].contains(e) && !sheets.contains($0.deletingLastPathComponent().path)
        }
    }

    /// Adds discs, or everything in folders.
    func add(_ urls: [URL]) async -> Int {
        adding = true
        defer { adding = false }
        let known = Set(games.map(\.path))
        let new = await Task.detached { Self.discs(in: urls).filter { !known.contains($0.path) }.compactMap(Self.read) }.value
        games += new
        games.sort { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        save()
        return new.count
    }

    func remove(_ g: Game) { games.removeAll { $0.id == g.id }; setCover(g, nil); save() }
    func rename(_ g: Game, _ title: String) { change(g.id) { $0.title = title } }
    private func change(_ id: UUID, _ f: (inout Game) -> Void) {
        guard let i = games.firstIndex(where: { $0.id == id }) else { return }
        f(&games[i])
        save()
    }

    func played(_ u: URL, info: Machine.DiscInfo) {
        if !games.contains(where: { $0.path == u.path }) {
            var g = Game(path: u.path, title: Self.tidy(u.deletingPathExtension().lastPathComponent), serial: info.serial, region: info.region)
            if let c = g.classic, !g.title.contains("(Disc") { g.title = c.title }
            games.append(g)
            games.sort { $0.title.localizedStandardCompare($1.title) == .orderedAscending }
        }
        if let g = games.first(where: { $0.path == u.path }) { change(g.id) { $0.lastPlayed = .now } }
    }
    func title(for d: Machine.DiscInfo) -> String {
        games.first { $0.path == d.url?.path }?.title ?? d.url.map { Self.tidy($0.deletingPathExtension().lastPathComponent) } ?? "PlayStation"
    }
    func owned(_ c: Classic) -> Game? { games.first { $0.classic?.id == c.id && $0.exists } }
    var recent: [Game] { games.filter { $0.lastPlayed != nil && $0.exists }.sorted { $0.lastPlayed! > $1.lastPlayed! } }

    // MARK: Covers

    private func coverURL(_ g: Game) -> URL { covers.appendingPathComponent("\(g.id).png") }
    /// Their own picture, or one beside the disc with its name (or "cover").
    func cover(_ g: Game) -> NSImage? {
        if let c = coverCache[g.id] { return c }
        let folder = g.url.deletingLastPathComponent(), name = g.url.deletingPathExtension().lastPathComponent
        let places = [coverURL(g)] + ["png", "jpg", "jpeg"].flatMap { [folder.appendingPathComponent("\(name).\($0)"), folder.appendingPathComponent("cover.\($0)")] }
        guard let i = places.lazy.compactMap({ NSImage(contentsOf: $0) }).first else { return nil }
        coverCache[g.id] = i
        return i
    }
    func setCover(_ g: Game, _ i: NSImage?) {
        coverCache[g.id] = i
        if let i, let t = i.tiffRepresentation, let png = NSBitmapImageRep(data: t)?.representation(using: .png, properties: [:]) { try? png.write(to: coverURL(g)) } else { try? FileManager.default.removeItem(at: coverURL(g)) }
        games = games
    }
}
