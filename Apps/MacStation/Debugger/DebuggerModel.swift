import AppKit
import StationKit
import SwiftUI

typealias JSON = [String: Any]

/// What the debugger's windows show. Everything's asked for on the
/// emulation thread, and arrives here.
@MainActor @Observable
final class DebuggerModel {
    struct Line: Identifiable, Equatable {
        var address: UInt32, op: UInt32, text: String, current: Bool
        var symbol: String?, file: String?, line: Int?, target: UInt32?, note: String?
        var breakpoint: Int?, breakpointEnabled = true
        var cycles = 0
        var id: UInt32 { address }
        init(_ d: JSON) {
            address = u32(d["address"]); op = u32(d["op"]); text = d["text"] as? String ?? ""; current = d["current"] as? Bool ?? false
            symbol = d["symbol"] as? String; file = d["file"] as? String; line = d["line"] as? Int; note = d["note"] as? String
            target = d["target"].map(u32); breakpoint = d["breakpoint"] as? Int; breakpointEnabled = d["breakpointEnabled"] as? Bool ?? true
            cycles = d["cycles"] as? Int ?? 0
        }
    }
    struct Register: Identifiable, Equatable { var name: String, value: UInt32, changed = false; var id: String { name } }
    struct Frame: Identifiable { var id: Int, pc: UInt32, name: String, file: String?, line: Int? }
    struct Breakpoint: Identifiable, Equatable {
        var id: Int, kind: String, place: String, condition: String, log: String, ignore: Int, hits: Int, enabled: Bool, address: UInt32, length: Int
        init(_ d: JSON) {
            id = d["id"] as? Int ?? 0; kind = d["kind"] as? String ?? ""; place = d["place"] as? String ?? ""; condition = d["condition"] as? String ?? ""
            log = d["log"] as? String ?? ""; ignore = d["ignore"] as? Int ?? 0; hits = d["hits"] as? Int ?? 0; enabled = d["enabled"] as? Bool ?? true
            address = u32(d["address"]); length = d["length"] as? Int ?? 4
        }
    }
    struct LogLine: Identifiable { var id: Int, seconds: Double, text: String }
    struct Hot: Identifiable { var address: UInt32, name: String, cycles: Int, percent: Double; var id: UInt32 { address } }
    struct Traced: Identifiable { var id: Int, address: UInt32, text: String, effect: String, place: String }

    // The disassembly
    var top: UInt32 = 0x8001_0000 { didSet { if top != oldValue { refreshCode() } } }
    var rows = 30 { didSet { if rows != oldValue { refreshCode() } } }
    private(set) var lines: [Line] = []
    private(set) var pc: UInt32 = 0
    private(set) var hottest = 1
    // Registers
    private(set) var general: [Register] = []
    private(set) var special: [Register] = []
    private(set) var cop0: [Register] = []
    private(set) var gteData: [Register] = []
    private(set) var gteControl: [Register] = []
    private(set) var cause = ""
    private(set) var inDelaySlot = false
    private(set) var stack: [Frame] = []
    private(set) var breakpoints: [Breakpoint] = []
    @ObservationIgnored private(set) var hardware: JSON = [:]
    private(set) var hardwareNumber = 0
    // Memory
    var memoryTop: UInt32 = 0x8001_0000 { didSet { if memoryTop != oldValue { refreshMemory() } } }
    var memoryRows = 16 { didSet { if memoryRows != oldValue { refreshMemory() } } }
    private(set) var memory: [UInt8] = []
    private(set) var memoryChanged: Set<Int> = []
    @ObservationIgnored private var memoryAt: UInt32 = 0
    // Logs
    private(set) var log: [LogLine] = []
    private(set) var tty = ""
    @ObservationIgnored private var logLast = 0
    @ObservationIgnored private var ttyTotal = 0
    private(set) var tracing = false
    private(set) var profiling = false
    private(set) var trace: [Traced] = []
    private(set) var profile: [Hot] = []
    private(set) var symbolCount = 0
    var error: String?
    /// How many windows are looking.
    var watchers = 0 { didSet { if watchers > 0 { poll() } else { timer?.invalidate(); timer = nil } } }
    @ObservationIgnored var wantsTrace = false
    @ObservationIgnored var wantsProfile = false
    @ObservationIgnored var wantsHardware = false
    @ObservationIgnored var wantsGTE = false
    @ObservationIgnored private var timer: Timer?
    @ObservationIgnored private var waiting = false
    @ObservationIgnored private var sources: [String: [String]] = [:]

    private var machine: Machine { .shared }

    private func poll() {
        refresh()
        guard timer == nil else { return }
        timer = Timer.scheduledTimer(withTimeInterval: 0.2, repeats: true) { _ in MainActor.assumeIsolated {
            let m = Machine.shared
            if m.isOn, !m.paused { m.debugger.refresh() }
        } }
    }

    /// The machine moved, or was changed. `follow` brings the disassembly to where it is.
    func changed(follow: Bool = false) {
        guard watchers > 0 else { return }
        refresh(follow: follow || machine.paused)
    }

    // MARK: Asking

    private func fetch(_ body: @escaping (Station) throws -> Any, _ then: @escaping (Any) -> Void) {
        guard let h = machine.host else { return }
        h.send { s in
            let r = Result { try body(s) }
            DispatchQueue.main.async { MainActor.assumeIsolated {
                switch r {
                case .success(let v): then(v)
                case .failure(let e): self.error = e.localizedDescription
                }
            } }
        }
    }

    func refresh(follow: Bool = false) {
        guard watchers > 0, !waiting || follow, machine.isOn else { return }
        waiting = true
        let (hw, g, tr, pr) = (wantsHardware, wantsGTE, wantsTrace, wantsProfile), (l, t) = (logLast, ttyTotal)
        fetch({ s in
            var d: JSON = ["registers": s.object("registers"), "stack": s.list("call_stack"), "breakpoints": s.list("breakpoints"),
                           "log": s.object("log", ["since": l]), "tty": s.object("tty", ["since": t]), "symbols": s.object("status")["symbols"] ?? 0]
            if hw { d["hardware"] = s.object("hardware") }
            if g { d["gte"] = s.object("gte") }
            if tr { d["trace"] = s.object("trace", ["count": 400]) }
            if pr { d["profile"] = s.object("profile", ["max": 60]) }
            return d
        }) { [self] v in
            waiting = false
            take(v as? JSON ?? [:], follow: follow)
        }
        if !follow { refreshCode() }
        refreshMemory()
    }

    private func take(_ d: JSON, follow: Bool) {
        let r = d["registers"] as? JSON ?? [:]
        let regs = { (list: Any?, old: [Register]) -> [Register] in
            let was = Dictionary(old.map { ($0.name, $0.value) }, uniquingKeysWith: { a, _ in a })
            return (list as? [JSON] ?? []).map { let v = u32($0["value"]), n = $0["name"] as? String ?? ""; return Register(name: n, value: v, changed: was[n].map { $0 != v } ?? false) }
        }
        general = regs(r["general"], general)
        cop0 = regs(r["cop0"], cop0)
        special = regs([["name": "pc", "value": r["pc"] ?? 0], ["name": "hi", "value": r["hi"] ?? 0], ["name": "lo", "value": r["lo"] ?? 0]], special)
        cause = (r["status"] as? JSON)?["cause"] as? String ?? ""
        inDelaySlot = r["delaySlot"] as? Bool ?? false
        pc = u32(r["pc"])
        if let g = d["gte"] as? JSON { gteData = regs(g["data"], gteData); gteControl = regs(g["control"], gteControl) }
        stack = (d["stack"] as? [JSON] ?? []).enumerated().map { i, f in
            Frame(id: i, pc: u32(f["pc"]), name: f["name"] as? String ?? hex8(u32(f["pc"])), file: f["file"] as? String, line: f["line"] as? Int)
        }
        let b = (d["breakpoints"] as? [JSON] ?? []).map(Breakpoint.init)
        if b != breakpoints { breakpoints = b }
        symbolCount = d["symbols"] as? Int ?? 0
        if let h = d["hardware"] as? JSON { hardware = h; hardwareNumber += 1 }
        if let l = d["log"] as? JSON, let new = l["lines"] as? [JSON], !new.isEmpty {
            log += new.map { LogLine(id: $0["number"] as? Int ?? 0, seconds: $0["seconds"] as? Double ?? 0, text: $0["text"] as? String ?? "") }
            log.removeFirst(max(0, log.count - 5000))
            logLast = l["last"] as? Int ?? logLast
        }
        if let t = d["tty"] as? JSON {
            let total = t["total"] as? Int ?? 0
            if total < ttyTotal { tty = "" }
            if total != ttyTotal { tty = String((tty + (t["text"] as? String ?? "")).suffix(60000)); ttyTotal = total }
        }
        if let t = d["trace"] as? JSON {
            tracing = t["on"] as? Bool ?? false
            trace = (t["lines"] as? [JSON] ?? []).enumerated().map { i, l in
                Traced(id: i, address: u32(l["address"]), text: l["text"] as? String ?? "", effect: (l["register"] as? String).map { "\($0) = \(hex8(u32(l["value"])))" } ?? "", place: l["place"] as? String ?? "")
            }
        }
        if let p = d["profile"] as? JSON {
            profiling = p["on"] as? Bool ?? false
            profile = (p["functions"] as? [JSON] ?? []).map { Hot(address: u32($0["address"]), name: $0["name"] as? String ?? "", cycles: $0["cycles"] as? Int ?? 0, percent: $0["percent"] as? Double ?? 0) }
        }
        if follow { show(pc) }
    }

    private func refreshCode() {
        guard watchers > 0 else { return }
        let (at, n) = (top, rows)
        fetch({ $0.list("disassemble", ["address": at, "count": n]) }) { [self] v in
            guard at == top else { return }
            lines = (v as? [JSON] ?? []).map(Line.init)
            hottest = max(1, lines.map(\.cycles).max() ?? 1)
        }
    }

    private func refreshMemory() {
        guard watchers > 0 else { return }
        let (at, n) = (memoryTop, memoryRows * 16)
        fetch({ $0.peek(at, n) }) { [self] v in
            guard at == memoryTop, let b = v as? [UInt8] else { return }
            memoryChanged = memoryAt == at && memory.count == b.count ? Set(b.indices.filter { b[$0] != memory[$0] }) : []
            memoryAt = at
            memory = b
        }
    }

    // MARK: Doing

    /// A command, then a look at what it changed.
    func run(_ name: String, _ a: JSON = [:], then: ((Any) -> Void)? = nil) {
        fetch({ try $0.command(name, a) }) { [self] v in then?(v); refresh(); refreshCode() }
    }

    func step(_ kind: String, _ a: JSON = [:]) {
        guard machine.host != nil else { return }
        run("step", a.merging(["kind": kind]) { x, _ in x }) { _ in Machine.shared.resume() }
    }
    func goBack(_ command: String) {
        machine.pause()
        run(command) { [self] _ in refresh(follow: true) }
    }
    /// F7 and ⇧F7 can each set off the other's button, and F5 ⇧F5's, so for a key it's whether Shift's down that counts. A click's what was clicked.
    private static func shifted(_ key: Int) -> Bool? {
        guard let e = NSApp.currentEvent, e.type == .keyDown, Int(e.keyCode) == key else { return nil }
        return e.modifierFlags.contains(.shift)
    }
    func f7(back: Bool) { if Self.shifted(98) ?? back { goBack("back") } else { step("into") } }
    func shiftF5() { if Self.shifted(96) ?? true { goBack("reverse_continue") } }

    /// Brings an address into view, if it isn't.
    func show(_ a: UInt32) {
        let offset = (a & ~3) &- top
        if offset < UInt32(max(rows - 4, 1) * 4) { refreshCode() } else { top = (a & ~3) &- UInt32(rows / 3 * 4) }
    }
    func go(_ expression: String, then: @escaping (UInt32) -> Void) {
        fetch({ try $0.command("evaluate", ["expression": expression]) }) { v in then(u32((v as? JSON)?["value"])) }
    }

    func toggleBreakpoint(_ l: Line) {
        if let id = l.breakpoint { run("delete_breakpoint", ["id": id]) } else { run("add_breakpoint", ["address": l.address]) }
    }
    func patch(_ address: UInt32, _ source: String) { run("assemble", ["address": address, "source": source, "write": true]) }
    func write(_ address: UInt32, _ byte: UInt8) { run("poke", ["address": address, "value": Int(byte), "size": 1]) }
    func setRegister(_ name: String, _ value: String) { run("set_register", ["name": name, "value": value]) }
    func clearLogs() { log = []; tty = ""; run("clear_log") }

    func loadSymbols() {
        let p = NSOpenPanel()
        p.message = "Choose symbols: an ELF file, or a map or symbol file"
        guard p.runModal() == .OK, let u = p.url else { return }
        run("load_symbols", ["path": u.path]) { v in
            let d = v as? JSON ?? [:]
            Machine.shared.say("Loaded \(d["symbols"] as? Int ?? 0) symbols")
        }
    }

    /// A line of the user's own source, if it's where the program says.
    func source(_ file: String, _ line: Int) -> String? {
        if sources[file] == nil { sources[file] = (try? String(contentsOfFile: file, encoding: .utf8))?.components(separatedBy: "\n") ?? [] }
        let l = sources[file]!
        return l.indices.contains(line - 1) ? l[line - 1].trimmingCharacters(in: .whitespaces) : nil
    }
}

func u32(_ v: Any?) -> UInt32 { (v as? NSNumber).map { UInt32(truncatingIfNeeded: $0.int64Value) } ?? 0 }
func hex8(_ v: UInt32) -> String { String(format: "%08X", v) }
