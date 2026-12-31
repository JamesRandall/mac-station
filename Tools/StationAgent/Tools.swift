#if canImport(CoreGraphics)
import CoreGraphics
#endif
import Foundation
import StationKit

public protocol ToolProvider: AnyObject {
    var toolList: [[String: Any]] { get }
    func call(_ name: String, _ arguments: [String: Any]) -> [String: Any]
}

public func textResult(_ s: String) -> [String: Any] { ["content": [["type": "text", "text": s]]] }
public func errorResult(_ s: String) -> [String: Any] { ["content": [["type": "text", "text": s]], "isError": true] }
func imageResult(_ png: Data, _ text: String) -> [String: Any] {
    ["content": [["type": "image", "data": png.base64EncodedString(), "mimeType": "image/png"], ["type": "text", "text": text]]]
}

public let agentInstructions = """
MacStation is a PlayStation (PS1) with a full debugger. Load a disc image or program with open, let it run with run or press, \
and look at it with screenshot. Buttons: up down left right cross circle square triangle l1 r1 l2 r2 l3 r3 start select. \
Everything is exact and repeatable: keep and restore take instant snapshots, and rewind, step_back and reverse_continue go back in time. \
Addresses can be numbers, hex strings ("0x80010000"), symbols, or expressions ("sp + 16"). RAM is 2 MB at 0x80000000; \
the scratchpad is 1 KB at 0x1F800000. load_symbols reads an ELF or linker map. A stopped console stays stopped until continue, step or run.
"""

/// The tools agents get. Most are the core's own commands, described.
public final class StationTools: ToolProvider {
    typealias Args = [String: Any]
    struct Tool {
        let name: String
        let about: String
        var properties: [String: [String: Any]] = [:]
        var required: [String] = []
        let run: (StationTools, Args) throws -> [String: Any]
    }

    let machine: AgentMachine

    public init(machine: AgentMachine) { self.machine = machine }

    public var toolList: [[String: Any]] {
        Self.tools.map { ["name": $0.name, "description": $0.about,
                          "inputSchema": ["type": "object", "properties": $0.properties, "required": $0.required] as [String: Any]] }
    }

    public func call(_ name: String, _ arguments: [String: Any]) -> [String: Any] {
        guard let t = Self.tools.first(where: { $0.name == name }) else { return errorResult("There's no tool called \(name).") }
        if let missing = t.required.first(where: { arguments[$0] == nil || arguments[$0] is NSNull }) { return errorResult("\(name) needs “\(missing)”.") }
        do { return try t.run(self, arguments) } catch { return errorResult(error.localizedDescription) }
    }

    // MARK: Helpers

    static func text(_ d: String) -> [String: Any] { ["type": "string", "description": d] }
    static func number(_ d: String) -> [String: Any] { ["type": "number", "description": d] }
    static func flag(_ d: String) -> [String: Any] { ["type": "boolean", "description": d] }
    static func address(_ d: String) -> [String: Any] { ["type": ["string", "integer"], "description": d + " A number, hex, a symbol or an expression."] }
    static func choice(_ d: String, _ c: [String]) -> [String: Any] { ["type": "string", "enum": c, "description": d] }
    static let buttons: [String: Any] = ["type": "array", "items": ["type": "string", "enum": PadButtons.names], "description": "Buttons to hold, together"]

    static func hex(_ v: Any?) -> String { String(format: "0x%08X", UInt32(truncatingIfNeeded: (v as? NSNumber)?.int64Value ?? 0)) }

    /// JSON, with addresses as people write them.
    static func pretty(_ v: Any) -> [String: Any] {
        let keys: Set = ["address", "pc", "npc", "value", "function", "sp", "returns", "target", "op", "control", "block", "adsr", "start", "hi", "lo"]
        func tidy(_ v: Any, _ key: String?) -> Any {
            if let d = v as? [String: Any] { return Dictionary(uniqueKeysWithValues: d.map { ($0.key, tidy($0.value, $0.key)) }) }
            if let a = v as? [Any] { return a.map { tidy($0, key == "addresses" ? "address" : nil) } }
            if let key, keys.contains(key), let n = v as? NSNumber { return hex(n) }
            return v
        }
        let t = tidy(v, nil)
        guard JSONSerialization.isValidJSONObject(t), let d = try? JSONSerialization.data(withJSONObject: t, options: [.sortedKeys, .withoutEscapingSlashes, .prettyPrinted]) else {
            return textResult(t is NSNull ? "Done." : "\(t)")
        }
        return textResult(String(decoding: d, as: UTF8.self))
    }

    func command(_ name: String, _ a: Args = [:]) throws -> Any { try machine.use { try $0.command(name, a) } }

    /// Where it is now, in a line or two.
    func place(_ why: [String: Any]?) throws -> [String: Any] {
        let s = try machine.use { s -> String in
            let st = s.object("status")
            let d = s.list("disassemble", ["count": 1]).first ?? [:]
            let place = (st["place"] as? String).map { " (\($0))" } ?? ""
            return "\(Self.hex(st["pc"]))\(place): \(d["text"] as? String ?? "")\nframe \(st["frame"] ?? 0), \(String(format: "%.3f", st["seconds"] as? Double ?? 0)) s"
        }
        let head = (why?["text"] as? String).map { $0 + "\n" } ?? ""
        return textResult(head + s)
    }

    func run(_ seconds: Double, buttons: [String]? = nil, port: Int = 1, sticks: [Int]? = nil) throws -> [String: Any]? {
        var pad: PadState?
        if buttons != nil || sticks != nil {
            var b: PadButtons = []
            for n in buttons ?? [] {
                guard let x = PadButtons(name: n) else { throw StationError("“\(n)” isn’t a button: \(PadButtons.names.joined(separator: ", ")).") }
                b.insert(x)
            }
            var s: [UInt8] = [128, 128, 128, 128]
            for (i, v) in (sticks ?? []).prefix(4).enumerated() { s[i] = UInt8(clamping: v) }
            pad = PadState(kind: .dualShock, buttons: b, sticks: s)
        }
        return try machine.advance(seconds: min(max(seconds, 0), 600), input: pad, port: max(0, min(1, port - 1)))
    }

    /// Sets a step going, and waits for it.
    func step(_ a: Args) throws -> [String: Any] {
        _ = try command("step", a)
        let why = try machine.advance(seconds: a["timeout"] as? Double ?? 10, input: nil, port: 0)
        if why == nil {
            _ = try command("cancel_step")
            return try place(["text": "It hasn’t got there yet, and has been left where it is."])
        }
        return try place(why)
    }

    static func passes(_ name: String, _ about: String, _ properties: [String: [String: Any]] = [:], required: [String] = [], command: String? = nil) -> Tool {
        Tool(name: name, about: about, properties: properties, required: required) { t, a in pretty(try t.command(command ?? name, a)) }
    }

    // MARK: The tools

    static let tools: [Tool] = [
        passes("status", "What's in the console and what it's doing: BIOS, disc, where the program is, time, picture size."),
        Tool(name: "open", about: "Load a disc image (cue, bin, chd, iso, img, ccd) or a program (PS-X EXE or ELF, whose symbols are loaded too) and start it.",
             properties: ["path": text("The file"), "restart": flag("Restart the console with it (the default); false swaps a disc while it's running")], required: ["path"]) { t, a in
            let r = try t.machine.open(a["path"] as? String ?? "", restart: a["restart"] as? Bool ?? true)
            return pretty(r)
        },
        passes("eject_disc", "Take the disc out.", ["restart": flag("Restart the console too")]),
        Tool(name: "power_cycle", about: "Switch the console off and on again.") { t, _ in
            _ = try t.command("power_cycle"); return textResult("Switched off and on again.")
        },
        Tool(name: "run", about: "Let the console run for some emulated seconds. Says so if a breakpoint stops it first.",
             properties: ["seconds": number("How long (1)")]) { t, a in
            try t.place(try t.run(a["seconds"] as? Double ?? 1))
        },
        Tool(name: "press", about: "Hold buttons (and sticks) on a controller for a time, let go, then run on for a moment.",
             properties: ["buttons": buttons, "seconds": number("How long to hold them (0.1)"), "after": number("How long to run on afterwards (0.25)"),
                          "port": number("Controller 1 or 2 (1)"),
                          "sticks": ["type": "array", "items": ["type": "integer"], "description": "Right X, right Y, left X, left Y: 0 to 255, 128 the middle"]],
             required: ["buttons"]) { t, a in
            let why = try t.run(a["seconds"] as? Double ?? 0.1, buttons: a["buttons"] as? [String] ?? [], port: a["port"] as? Int ?? 1, sticks: a["sticks"] as? [Int])
            return try t.place(try why ?? t.run(a["after"] as? Double ?? 0.25))
        },
        Tool(name: "play", about: "A sequence of button presses in one go, for menus and combos.",
             properties: ["steps": ["type": "array", "items": ["type": "object", "properties": ["buttons": buttons, "seconds": number("How long (0.1)")]] as [String: Any],
                                    "description": "In order; no buttons is a wait"]], required: ["steps"]) { t, a in
            for s in a["steps"] as? [[String: Any]] ?? [] {
                if let why = try t.run(s["seconds"] as? Double ?? 0.1, buttons: s["buttons"] as? [String] ?? []) { return try t.place(why) }
            }
            return try t.place(try t.run(0.1))
        },
        Tool(name: "screenshot", about: "The picture on the television now.") { t, _ in
            let p = try t.machine.use { $0.picture() }
            guard let png = p.television?.png else { return errorResult("There’s no picture.") }
            return imageResult(png, "\(p.width) x \(p.height), frame \(p.number)")
        },
        Tool(name: "view_vram", about: "All of video memory as a picture, 1024 x 512: frame buffers, textures and palettes.",
             properties: ["x": number("Left of the part to show"), "y": number("Top"), "width": number("Width"), "height": number("Height")]) { t, a in
            let px = try t.machine.use { $0.vram() }
            guard let whole = CGImage.pixels(px, width: 1024, height: 512) else { return errorResult("There’s no picture.") }
            let n = { (k: String, d: Int) in (a[k] as? NSNumber)?.intValue ?? d }
            let r = CGRect(x: n("x", 0), y: n("y", 0), width: n("width", 1024), height: n("height", 512))
            guard let png = whole.cropping(to: r)?.png else { return errorResult("That’s outside video memory.") }
            return imageResult(png, "\(Int(r.width)) x \(Int(r.height)) from (\(Int(r.minX)), \(Int(r.minY)))")
        },
        passes("keep", "Take an instant snapshot of the whole console, under a name.", ["name": text("What to call it")]),
        Tool(name: "restore", about: "Go back to a kept snapshot, exactly.", properties: ["name": text("Which")]) { t, a in
            _ = try t.command("restore", a); return try t.place(["text": "Restored."])
        },
        passes("snapshots", "The snapshots that have been kept."),
        Tool(name: "save_state", about: "Save the console to a file.", properties: ["path": text("Where")], required: ["path"]) { t, a in
            try t.machine.use { $0.saveState() }.write(to: URL(fileURLWithPath: a["path"] as? String ?? ""))
            return textResult("Saved.")
        },
        Tool(name: "load_state", about: "Load a saved console from a file.", properties: ["path": text("Which")], required: ["path"]) { t, a in
            let d = try Data(contentsOf: URL(fileURLWithPath: a["path"] as? String ?? ""))
            try t.machine.use { try $0.loadState(d) }
            return try t.place(["text": "Loaded."])
        },
        passes("set_input", "Hold buttons down until told otherwise (press is easier).",
               ["buttons": buttons, "port": number("1 or 2"), "kind": choice("What's plugged in", ["none", "digital", "dualshock"]),
                "sticks": ["type": "array", "items": ["type": "integer"], "description": "Right X, right Y, left X, left Y"]], command: "input"),
        passes("options", "How the console behaves.", ["fastBoot": flag("Skip the BIOS's opening"), "discSpeed": number("Times the real drive's speed, for loading"),
                                                        "mutedVoices": number("A mask of SPU voices to silence")]),
        Tool(name: "pause", about: "Hold the console still (in the app).") { t, _ in try t.machine.setRunning(false); return try t.place(["text": "Paused."]) },
        Tool(name: "continue", about: "Carry on after a breakpoint. In the app it then runs by itself; without a window, for up to `seconds`.",
             properties: ["seconds": number("How long to wait for the next breakpoint (5)")]) { t, a in
            let why = try t.machine.advance(seconds: a["seconds"] as? Double ?? 5, input: nil, port: 0)
            if why == nil { try? t.machine.setRunning(true) }
            return try t.place(why ?? ["text": "Still running: nothing stopped it."])
        },
        Tool(name: "step", about: "Step the CPU: into (one instruction, or `count`), over calls, out of the subroutine, by source line, or to the next frame, scanline or interrupt.",
             properties: ["kind": choice("What to step", ["into", "over", "out", "line", "line_over", "frame", "scanline", "interrupt"]),
                          "count": number("How many (1)"), "line": number("The scanline to stop at")]) { t, a in try t.step(a) },
        Tool(name: "run_to", about: "Run until the program reaches an address.",
             properties: ["address": address("Where to stop."), "timeout": number("Emulated seconds to wait (10)")], required: ["address"]) { t, a in
            var a = a; a["kind"] = "to"; return try t.step(a)
        },
        Tool(name: "step_back", about: "Undo instructions: the console goes back in time.", properties: ["count": number("How many (1)")]) { t, a in
            _ = try t.command("back", a); return try t.place(nil)
        },
        Tool(name: "reverse_continue", about: "Run backwards to the last time a breakpoint or watchpoint would have stopped it: who wrote this value?") { t, _ in
            let r = try t.command("reverse_continue") as? [String: Any]
            return try t.place(r?["reason"] as? [String: Any])
        },
        Tool(name: "rewind", about: "Go back some seconds (up to about a minute).", properties: ["seconds": number("How far (1)")]) { t, a in
            _ = try t.command("rewind", a); return try t.place(nil)
        },
        Tool(name: "registers", about: "The CPU's registers. With gte, the geometry engine's too.", properties: ["gte": flag("Include the GTE")]) { t, a in
            let r = try t.command("registers") as? [String: Any] ?? [:]
            var lines = ["pc=\(hex(r["pc"])) hi=\(hex(r["hi"])) lo=\(hex(r["lo"]))"]
            func rows(_ l: Any?) {
                let l = l as? [[String: Any]] ?? []
                for i in stride(from: 0, to: l.count, by: 4) {
                    lines.append(l[i..<min(i + 4, l.count)].map { "\($0["name"] ?? "")=\(hex($0["value"]))" }.joined(separator: " "))
                }
            }
            rows(r["general"]); rows(r["cop0"])
            if a["gte"] as? Bool == true, let g = try t.command("gte") as? [String: Any] { lines.append("GTE:"); rows(g["data"]); rows(g["control"]) }
            return textResult(lines.joined(separator: "\n"))
        },
        passes("set_register", "Change a register.", ["name": text("Such as a0, pc or sr"), "value": address("Its new value.")], required: ["name", "value"]),
        Tool(name: "read_memory", about: "Memory, as hex and text.", properties: ["address": address("Where."), "length": number("How many bytes (128)")], required: ["address"]) { t, a in
            var a = a; a["length"] = min((a["length"] as? NSNumber)?.intValue ?? 128, 16384)
            let r = try t.command("peek", a) as? [String: Any] ?? [:]
            let at = UInt32(truncatingIfNeeded: (r["address"] as? NSNumber)?.int64Value ?? 0)
            let b = Array((r["hex"] as? String ?? "").utf8)
            let bytes = stride(from: 0, to: b.count, by: 2).compactMap { UInt8(String(decoding: b[$0..<$0 + 2], as: UTF8.self), radix: 16) }
            return textResult(stride(from: 0, to: bytes.count, by: 16).map { i in
                let row = bytes[i..<min(i + 16, bytes.count)]
                let h = row.map { String(format: "%02X", $0) }.joined(separator: " ").padding(toLength: 47, withPad: " ", startingAt: 0)
                return String(format: "%08X  ", at &+ UInt32(i)) + h + "  " + String(row.map { (32..<127).contains($0) ? Character(UnicodeScalar($0)) : "." })
            }.joined(separator: "\n"))
        },
        passes("write_memory", "Change memory: hex bytes, text, or a value of a size.",
               ["address": address("Where."), "hex": text("Bytes, such as \"0A 00\""), "text": text("Text"), "value": address("A number."), "size": number("Its size: 1, 2 or 4 bytes (4)")],
               required: ["address"], command: "poke"),
        passes("search_memory", "Find bytes, text or a value in RAM. Give an earlier search's addresses as `within` to narrow it down as the value changes.",
               ["hex": text("Bytes"), "text": text("Text"), "value": address("A number."), "size": number("1, 2 or 4 bytes (4)"),
                "within": ["type": "array", "items": ["type": "integer"], "description": "Addresses to look at again"], "max": number("How many to list (100)")], command: "search"),
        Tool(name: "disassemble", about: "The code at an address (or where the program is).",
             properties: ["address": address("Where (PC)."), "count": number("Instructions (24)"), "before": number("Instructions before it to show too")]) { t, a in
            var a = a; if a["count"] == nil { a["count"] = 24 }
            let l = try t.command("disassemble", a) as? [[String: Any]] ?? []
            return textResult(l.map { d in
                let head = (d["symbol"] as? String).map { "\($0):\n" } ?? ""
                let mark = d["current"] as? Bool == true ? "→" : d["breakpoint"] != nil ? "●" : " "
                let note = (d["note"] as? String).map { "   ; \($0)" } ?? ""
                return "\(head)\(mark) \(hex(d["address"]).dropFirst(2))  \(hex(d["op"]).dropFirst(2))  \(d["text"] ?? "")\(note)"
            }.joined(separator: "\n"))
        },
        passes("assemble", "Assemble MIPS code at an address, and write it there unless told not to. Delay slots aren't filled for you.",
               ["address": address("Where it goes."), "source": text("One instruction, label or directive to a line"), "write": flag("Put it in memory")], required: ["address", "source"]),
        passes("add_breakpoint", "Stop when code runs (execute), memory is read or written (read, write, access), the CPU has an exception, an interrupt is taken, or the BIOS is called.",
               ["kind": choice("What sort (execute)", ["execute", "read", "write", "access", "exception", "interrupt", "bios"]),
                "address": address("Where; for bios, the table and number as 0xA03F; for exception, a mask of codes."), "length": number("Bytes to watch (4)"),
                "source": text("For interrupt: VBlank, GPU, CD-ROM, DMA, Timer 0-2, Controller, SPU"), "file": text("Or a source file…"), "line": number("…and line"),
                "condition": text("Only when this is true, such as a0 == 5 && [sp + 16] > 100"), "log": text("Don't stop: log this, with {expressions}"),
                "ignore": number("Let it pass this many times first")]),
        passes("breakpoints", "The breakpoints, and how often each has been met."),
        passes("update_breakpoint", "Change a breakpoint.", ["id": number("Which"), "enabled": flag("On or off"), "condition": text("A condition"), "log": text("Text to log"), "ignore": number("Times to ignore")], required: ["id"]),
        passes("delete_breakpoint", "Delete a breakpoint, or all of them.", ["id": number("Which"), "all": flag("All of them")]),
        passes("call_stack", "Who called whom to get here."),
        passes("evaluate", "Work out an expression: registers, symbols, [memory], b[…], h[…], and C's operators.", ["expression": text("Such as [gp + 0x20] & 0xFF")], required: ["expression"]),
        passes("hardware", "The hardware's state: interrupts, DMA, timers, GPU, sound voices, CD-ROM and controllers."),
        passes("trace", "Record every instruction. Turn it on, run, then read the last of them with the values they made.", ["on": flag("Start or stop"), "count": number("How many to list (100)")]),
        passes("profile", "Find where the time goes, by function. Turn it on, run, then read it.", ["on": flag("Start or stop"), "clear": flag("Start again from nothing"), "max": number("How many functions (40)")]),
        passes("debug_log", "What log points have written.", ["since": number("Only lines after this number")], command: "log"),
        passes("tty", "What the program has printed.", ["since": number("Only after this many characters")]),
        passes("load_symbols", "Names for addresses, from an ELF, a linker map or lines of \"address name\". ELFs with debug information have source lines too.",
               ["path": text("The file"), "replace": flag("Forget the others")], required: ["path"]),
        passes("find_symbols", "Look symbols up by name.", ["text": text("Part of the name"), "max": number("How many (100)")]),
        passes("add_symbol", "Name an address.", ["name": text("Its name"), "address": address("Where.")], required: ["name", "address"]),
        passes("disc_files", "The files on the disc.", ["path": text("A folder on it")]),
        passes("memory_card", "The saves on a memory card.", ["slot": number("1 or 2")], command: "card"),
    ]
}
