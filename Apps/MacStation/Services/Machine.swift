import AppKit
import StationAgent
import StationKit
import SwiftUI
import UniformTypeIdentifiers

/// The console in the window: what the menus, toolbar, library and agents
/// all work.
@MainActor @Observable
final class Machine {
    static let shared = Machine()

    struct DiscInfo: Equatable {
        var url: URL?
        var serial: String?
        var label = ""
        var region = ""
        /// What saves and states are filed under.
        var key: String { (serial ?? url?.deletingPathExtension().lastPathComponent ?? "console").replacingOccurrences(of: "/", with: "-") }
    }

    @ObservationIgnored private(set) var host: EmulatorHost?
    @ObservationIgnored var renderer: Renderer?
    /// How many times it's been switched on.
    private(set) var timesOn = 0
    private(set) var isOn = false
    private(set) var disc: DiscInfo?
    private(set) var program: URL?
    private(set) var biosName = ""
    private(set) var paused = false
    private(set) var fullSpeed = false
    /// Why the debugger stopped it, while it's stopped.
    private(set) var stopReason: String?
    private(set) var stopNumber = 0
    private(set) var recording: URL?
    @ObservationIgnored private var recorder: VideoRecorder?
    var error: String?
    /// A passing message over the picture.
    private(set) var notice: String?
    var showingTimeline = false
    private(set) var driveBusy = false
    private(set) var cardBusy = [false, false]
    private(set) var speed = 0.0
    private(set) var pictureSize = CGSize(width: 320, height: 240)
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var pausedByBackground = false
    @ObservationIgnored private var cardFiles: [URL?] = [nil, nil]
    @ObservationIgnored let debugger = DebuggerModel()

    static let discTypes = ["cue", "bin", "chd", "iso", "img", "ccd"]
    static let programTypes = ["exe", "elf", "psexe", "psx"]
    static let stateType = "macstationstate"
    nonisolated static func canOpen(_ u: URL) -> Bool {
        let e = u.pathExtension.lowercased()
        return ["cue", "bin", "chd", "iso", "img", "ccd", "exe", "elf", "psexe", "psx", "macstationstate"].contains(e)
    }

    var title: String {
        if let program { return program.deletingPathExtension().lastPathComponent }
        if let disc { return GameLibrary.shared.title(for: disc) }
        return "MacStation"
    }

    // MARK: On and off

    /// Switches it on, if it isn't, showing its window.
    @discardableResult
    func switchOn() -> EmulatorHost? {
        if let host { return host }
        do {
            let settings = AppSettings.shared
            let station = try Station(bios: settings.biosData())
            biosName = station.object("status")["bios"] as? String ?? ""
            applyOptions(station)
            let h = EmulatorHost(station: station)
            h.onStop = { r, agent in Task { @MainActor in Machine.shared.stopped(r, byAgent: agent) } }
            h.onRumble = { p, s, l in Task { @MainActor in InputCenter.shared.rumble(port: p, small: s, large: l) } }
            h.onCardWritten = { slot, d in Task { @MainActor in Machine.shared.saveCard(slot, d) } }
            host = h
            isOn = true
            timesOn += 1
            paused = false
            stopReason = nil
            insertCards()
            applyVolume()
            renderer?.host = h
            InputCenter.shared.attach(h)
            timer = Timer.scheduledTimer(withTimeInterval: 0.1, repeats: true) { _ in MainActor.assumeIsolated { Machine.shared.tick() } }
            AppAgent.shared.start()
            return h
        } catch {
            self.error = error.localizedDescription
            return nil
        }
    }

    /// The window's closed: remembers where the game was, and switches off.
    func switchOff() {
        guard let h = host else { return }
        saveResume()
        if recording != nil { toggleRecording() }
        h.shutDown()
        // (Written as it stopped: in time for whatever's next.)
        RunLoop.main.run(until: Date().addingTimeInterval(0.02))
        timer?.invalidate()
        host = nil
        renderer?.host = nil
        InputCenter.shared.attach(nil)
        (isOn, disc, program, stopReason, notice) = (false, nil, nil, nil, nil)
    }

    private func applyOptions(_ s: Station) {
        let o = AppSettings.shared
        _ = try? s.command("options", ["fastBoot": o.fastBoot, "discSpeed": o.discSpeed, "rewind": o.rewindEnabled])
    }
    func optionsChanged() {
        let o = AppSettings.shared, a: [String: Any] = ["fastBoot": o.fastBoot, "discSpeed": o.discSpeed, "rewind": o.rewindEnabled]
        host?.send { _ = try? $0.command("options", a) }
        InputCenter.shared.update()
    }
    func applyVolume() {
        let s = AppSettings.shared
        host?.audio.setVolume(s.muted ? 0 : Float(s.volume))
    }

    private func tick() {
        guard let p = host?.published else { return }
        if driveBusy != p.driveBusy { driveBusy = p.driveBusy }
        if cardBusy != p.cardBusy { cardBusy = p.cardBusy }
        let v = paused ? 0 : (p.speed * 20).rounded() / 20
        if speed != v { speed = v }
        let size = CGSize(width: p.picture.width, height: p.picture.height)
        if size != pictureSize { pictureSize = size }
    }

    private func `do`(_ body: () throws -> Void) {
        do { try body() } catch { self.error = error.localizedDescription }
    }

    func say(_ s: String) {
        notice = s
        Task { try? await Task.sleep(for: .seconds(1.8)); if notice == s { notice = nil } }
    }

    // MARK: Discs and programs

    /// Opens a disc, program or state, as a double-click or a drop does.
    func open(_ u: URL, resume: Bool = false) {
        Windows.open(.console)
        self.do {
            if u.pathExtension.lowercased() == Self.stateType { try loadState(u); return }
            _ = try start(u, restart: true)
            if resume, let r = resumeURL, FileManager.default.fileExists(atPath: r.path) { try loadState(r); say("Picked up where you left off") }
        }
    }

    func start(_ u: URL, restart: Bool) throws -> Any {
        saveResume()
        guard let h = switchOn() else { throw StationError(error ?? "The console couldn’t start.") }
        let isProgram = StationAgent.isProgram(u.path)
        let r = try h.ask { s -> Any in
            if isProgram { _ = try s.command("eject_disc", ["restart": true]) }
            return try s.command(isProgram ? "load_program" : "insert_disc", ["path": u.path, "restart": restart])
        }
        if isProgram {
            (program, disc) = (u, nil)
        } else {
            let d = r as? [String: Any] ?? [:]
            if restart { program = nil }
            disc = DiscInfo(url: u, serial: d["serial"] as? String, label: d["label"] as? String ?? "", region: d["region"] as? String ?? "")
            GameLibrary.shared.played(u, info: disc!)
        }
        AppSettings.shared.remember(u)
        NSDocumentController.shared.noteNewRecentDocumentURL(u)
        if restart { resume(); insertCards() }
        debugger.changed()
        return r
    }

    func openDisc(swap: Bool = false) {
        let p = NSOpenPanel()
        p.allowedContentTypes = (Self.discTypes + (swap ? [] : Self.programTypes + [Self.stateType])).compactMap { UTType(filenameExtension: $0) }
        p.message = swap ? "Choose the disc to swap in" : "Choose a disc image or program"
        guard p.runModal() == .OK, let u = p.url else { return }
        if swap { swapDisc(u) } else { open(u) }
    }
    func swapDisc(_ u: URL) { self.do { _ = try start(u, restart: false); say("Swapped the disc") } }

    /// The other discs of a game that has several, beside this one.
    var otherDiscs: [URL] {
        guard let u = disc?.url else { return [] }
        let name = { (u: URL) in u.deletingPathExtension().lastPathComponent.replacingOccurrences(of: #"\(?(disc|disk|cd) ?\d\)?"#, with: "#", options: [.regularExpression, .caseInsensitive]) }
        guard name(u).contains("#") else { return [] }
        let l = (try? FileManager.default.contentsOfDirectory(at: u.deletingLastPathComponent(), includingPropertiesForKeys: nil)) ?? []
        return l.filter { $0.pathExtension.lowercased() == u.pathExtension.lowercased() && name($0) == name(u) }.sorted { $0.path < $1.path }
    }

    func eject() {
        host?.send { _ = try? $0.command("eject_disc") }
        disc = nil
    }
    func reset() { host?.send { _ = try? $0.command("reset") }; resume(); reload(); say("Reset") }
    func powerCycle() { host?.send { _ = try? $0.command("power_cycle") }; resume(); reload(); say("Off and on again") }
    /// A program isn't on a disc, so it has to be put back.
    private func reload() {
        if let p = program { host?.send { _ = try? $0.command("load_program", ["path": p.path]) } }
    }

    /// A different BIOS: a new console, with the same disc.
    func biosChanged() {
        guard isOn else { return }
        let u = program ?? disc?.url
        switchOff()
        switchOn()
        if let u { self.do { _ = try start(u, restart: true) } }
    }

    // MARK: Running

    func togglePause() { if paused { resume() } else { pause() } }
    func pause() { host?.isPaused = true; paused = true; debugger.changed() }
    func resume() {
        paused = false
        stopReason = nil
        host?.isPaused = false
        debugger.changed()
    }
    func toggleSpeed() { fullSpeed.toggle(); host?.isUnlimited = fullSpeed }
    /// Debuggers attached from outside, which show where it stopped themselves.
    @ObservationIgnored var debuggers = 0
    private func stopped(_ r: [String: Any], byAgent: Bool) {
        paused = true
        stopReason = r["text"] as? String ?? "Stopped"
        stopNumber += 1
        debugger.changed(follow: true)
        if r["kind"] as? String == "breakpoint", !byAgent, debuggers == 0 { Windows.open(.debugger) }
    }
    /// It was stopped or set going by someone else (an agent).
    func sync() {
        paused = host?.isPaused ?? false
        if !paused { stopReason = nil }
        debugger.changed(follow: paused)
    }

    func background(_ away: Bool) {
        guard AppSettings.shared.pauseInBackground, isOn else { return }
        if away, !paused { pausedByBackground = true; pause() } else if !away, pausedByBackground { pausedByBackground = false; resume() }
    }

    func rewind(_ seconds: Double) {
        guard let h = host else { return }
        self.do { _ = try h.ask { try $0.command("rewind", ["seconds": seconds]) }; say("Back \(Int(seconds)) second\(seconds == 1 ? "" : "s")"); debugger.changed(follow: true) }
    }

    // MARK: States

    private func stateFolder(_ key: String) -> URL { AppSettings.folder("States/\(key)") }
    private var key: String? { program.map { $0.deletingPathExtension().lastPathComponent } ?? disc?.key }
    private var resumeURL: URL? { key.map { stateFolder($0).appendingPathComponent("Resume.\(Self.stateType)") } }
    func hasResume(_ info: DiscInfo) -> Bool { FileManager.default.fileExists(atPath: stateFolder(info.key).appendingPathComponent("Resume.\(Self.stateType)").path) }

    private func saveResume() {
        guard let h = host, let u = resumeURL, h.published.now > UInt64(Station.hz * 10) else { return }
        try? h.ask { $0.saveState() }.write(to: u)
    }

    private func saveState(_ u: URL) throws {
        guard let h = host else { return }
        let state = try h.ask { $0.saveState() }
        let info: [String: Any] = ["disc": disc?.url?.path ?? "", "program": program?.path ?? "", "title": title, "date": Date().timeIntervalSince1970,
                                   "picture": h.published.picture.television?.png?.base64EncodedString() ?? "", "state": state.count]
        // A line of JSON about it, then the state.
        var d = try JSONSerialization.data(withJSONObject: info)
        d.append(0x0A)
        d.append(try (state as NSData).compressed(using: .lz4) as Data)
        try d.write(to: u)
    }

    private func loadState(_ u: URL) throws {
        var d = try Data(contentsOf: u)
        if d.first == UInt8(ascii: "{"), let nl = d.firstIndex(of: 0x0A) {
            let info = try JSONSerialization.jsonObject(with: d[..<nl]) as? [String: Any] ?? [:]
            d = try (Data(d[(nl + 1)...]) as NSData).decompressed(using: .lz4) as Data
            // Its disc, if that isn't the one in.
            for k in ["disc", "program"] {
                if let p = info[k] as? String, !p.isEmpty, p != (k == "disc" ? disc?.url : program)?.path {
                    guard FileManager.default.fileExists(atPath: p) else { throw StationError("This state needs “\((p as NSString).lastPathComponent)”, which isn’t where it was.") }
                    _ = try start(URL(fileURLWithPath: p), restart: true)
                }
            }
        }
        guard let h = switchOn() else { return }
        let state = d
        try h.ask { try $0.loadState(state) }
        debugger.changed(follow: true)
    }

    func quickURL(_ slot: Int) -> URL { stateFolder(key ?? "console").appendingPathComponent("Quick \(slot).\(Self.stateType)") }
    func quickSave(_ slot: Int = 1) { self.do { try saveState(quickURL(slot)); say("Saved\(slot > 1 ? " in slot \(slot)" : "")") } }
    func quickLoad(_ slot: Int = 1) {
        guard FileManager.default.fileExists(atPath: quickURL(slot).path) else { return say("Nothing’s been saved\(slot > 1 ? " in slot \(slot)" : "") yet") }
        self.do { try loadState(quickURL(slot)); say("Loaded") }
    }
    func saveStateAs() {
        let p = NSSavePanel()
        p.nameFieldStringValue = "\(title).\(Self.stateType)"
        if p.runModal() == .OK, let u = p.url { self.do { try saveState(u) } }
    }
    func loadStateFrom() {
        let p = NSOpenPanel()
        p.allowedContentTypes = [UTType(filenameExtension: Self.stateType)].compactMap(\.self)
        if p.runModal() == .OK, let u = p.url { self.do { try loadState(u) } }
    }

    // MARK: Memory cards

    static let cardFolder = AppSettings.folder("Memory Cards")
    static let noCard = "none"
    /// What's in a slot: a file in the cards folder, or nothing.
    func cardName(_ slot: Int) -> String {
        if slot == 0, AppSettings.shared.cardPerGame, let disc { return "\(disc.key).mcd" }
        return AppSettings.store.string(forKey: "card\(slot)") ?? (slot == 0 ? "Card 1.mcd" : "Card 2.mcd")
    }
    var cards: [String] {
        ((try? FileManager.default.contentsOfDirectory(atPath: Self.cardFolder.path)) ?? []).filter { ["mcd", "mcr"].contains(($0 as NSString).pathExtension.lowercased()) }.sorted()
    }
    func chooseCard(_ slot: Int, _ name: String) {
        AppSettings.store.set(name, forKey: "card\(slot)")
        insertCards()
    }
    func insertCards() {
        guard let h = host else { return }
        for slot in 0..<2 {
            let name = cardName(slot)
            guard name != Self.noCard else { cardFiles[slot] = nil; h.send { $0.insertCard(slot, nil) }; continue }
            let u = Self.cardFolder.appendingPathComponent(name)
            if !FileManager.default.fileExists(atPath: u.path) { _ = try? Station.command("new_card", ["path": u.path]) }
            // (The same card's left in: taking it out would make games look at it again.)
            if cardFiles[slot] == u, h.published.now > 0 { let d = try? Data(contentsOf: u); h.send { if $0.card(slot) != d { $0.insertCard(slot, d) } }; continue }
            cardFiles[slot] = u
            let d = try? Data(contentsOf: u)
            h.send { $0.insertCard(slot, d) }
        }
    }
    private func saveCard(_ slot: Int, _ d: Data) {
        guard let u = cardFiles[slot] else { return }
        self.do { try d.write(to: u, options: .atomic) }
    }

    // MARK: Pictures and movies

    private func newFile(_ kind: String, _ ext: String) -> URL {
        let f = Date.now.formatted(.iso8601.year().month().day().time(includingFractionalSeconds: false).timeSeparator(.omitted)).replacingOccurrences(of: "T", with: " at ")
        let folder = AppSettings.isSelfTest ? AppSettings.folder : URL.picturesDirectory.appendingPathComponent("MacStation")
        try? FileManager.default.createDirectory(at: folder, withIntermediateDirectories: true)
        return folder.appendingPathComponent("\(title.replacingOccurrences(of: "/", with: "-")) \(kind) \(f).\(ext)")
    }
    func screenshot() {
        guard let png = host?.published.picture.television?.png else { return }
        let u = newFile("Screenshot", "png")
        self.do { try png.write(to: u); say("Saved to Pictures ▸ MacStation") }
    }
    func copyScreenshot() {
        guard let i = host?.published.picture.television else { return }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.writeObjects([NSImage(cgImage: i, size: .zero)])
        say("Copied")
    }
    func toggleRecording() {
        if let r = recorder {
            host?.setRecorder(nil)
            (recorder, recording) = (nil, nil)
            Task { do { try await r.finish(); say("Saved to Pictures ▸ MacStation") } catch { self.error = error.localizedDescription } }
        } else {
            self.do {
                let r = try VideoRecorder(url: newFile("Movie", "mp4"))
                (recorder, recording) = (r, r.url)
                host?.setRecorder(r)
            }
        }
    }
}

/// The app's windows, opened from anywhere.
@MainActor
enum Windows {
    enum ID: String { case welcome, console, library, debugger, vram, cards, disc, bios, agentSetup = "mcp-setup", agentLog = "mcp-log", whatsNew = "whats-new" }
    static var action: OpenWindowAction?
    static var dismiss: DismissWindowAction?
    static func adopt(_ open: OpenWindowAction, _ dismiss: DismissWindowAction) {
        let first = action == nil
        (action, self.dismiss) = (open, dismiss)
        if first { Task { AppDelegate.ready() } }
    }
    static func open(_ id: ID) {
        action?(id: id.rawValue)
        NSApp.activate()
    }
}
