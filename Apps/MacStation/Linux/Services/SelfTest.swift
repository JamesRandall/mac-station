import StationKit
import CGtk
import Foundation

/// With MACSTATION_SELFTEST set to a folder, the app goes through its own
/// windows with a disc (MACSTATION_SELFTEST_DISC), saves a picture of each
/// there, writes results.txt, and quits. Its settings and files are its own.
@MainActor
enum SelfTest {
    private static var lines: [String] = []
    private static var folder: URL { AppSettings.selfTestFolder! }

    private static func check(_ what: String, _ ok: Bool, _ detail: String = "") {
        lines.append("\(ok ? "pass" : "FAIL")  \(what)\(detail.isEmpty ? "" : "  (\(detail))")")
        try? lines.joined(separator: "\n").write(to: folder.appendingPathComponent("results.txt"), atomically: true, encoding: .utf8)
    }
    private static func wait(_ s: Double) async { try? await Task.sleep(for: .seconds(s)) }
    private static func until(_ s: Double, _ f: () -> Bool) async -> Bool {
        let end = Date().addingTimeInterval(s)
        while Date() < end { if f() { return true }; await wait(0.05) }
        return f()
    }
    private static func shoot(_ id: Windows.ID, as name: String? = nil) async {
        guard let w = Windows.existing(id) else { return check("window \(id.rawValue)", false) }
        await shoot(w, as: name ?? id.rawValue)
    }
    private static func shoot(_ w: Widget, as name: String) async {
        let u = folder.appendingPathComponent("\(name).png")
        await Capture.writeAfterPaint(w, to: u.path)
        let size = (try? FileManager.default.attributesOfItem(atPath: u.path)[.size] as? Int) ?? 0
        check("window \(name)", size > 2000, "\(w.width)x\(w.height), \(size) bytes")
    }

    static func start() {
        // (Its windows may well be behind somebody's.)
        let activity = ProcessInfo.processInfo.beginActivity(options: .userInitiated, reason: "Testing")
        Task {
            await run()
            Updates.test { check($0, $1) }
            ProcessInfo.processInfo.endActivity(activity)
            check("finished", true)
            Application.shared.quit()
        }
    }

    /// A state from further on is somewhere to go at once, not time to wait for.
    private static func loadsLaterStates(_ h: EmulatorHost) async {
        let hz = UInt64(Station.hz)
        guard let (late, then) = try? h.ask({ s -> (Data, UInt64) in
            let early = s.saveState(), end = s.now + 5 * hz
            while s.now < end { _ = s.run(cycles: hz / 50) }
            let late = (s.saveState(), s.now)
            try s.loadState(early)
            return late
        }) else { return check("keeps a state from further on", false) }
        await wait(0.3)
        try? h.ask { try $0.loadState(late) }
        check("goes on at once from a later state", await until(1) { h.published.now > then + hz / 5 }, "\((Double(h.published.now) - Double(then)) / Double(hz)) s on")
    }

    /// A menu's command, as its key would have it.
    private static func press(_ command: String, _ key: String) {
        let c = Commands.all.first { $0.id == command }
        check("\(key) is \(command)’s", c?.keys.contains(key) == true)
        g_action_group_activate_action(OpaquePointer(Application.shared.app), command, nil)
    }

    /// Closing the window and switching on again: it's the new console that's to be seen.
    private static func reopens() async {
        let m = Machine.shared
        // (Closing the last window is leaving, and the welcome screen goes as it's switched on: so there's another.)
        Windows.open(.whatsNew)
        for turn in 1...3 {
            Windows.open(.console)
            m.switchOn()
            await wait(1)
            let r = m.renderer, n = r?.draws ?? 0
            await wait(1)
            check("the window's drawn, opening \(turn)", (r?.draws ?? 0) - n > 20, "\((r?.draws ?? 0) - n) a second")
            check("with what's running, opening \(turn)", m.host != nil && r != nil && r?.host === m.host && r?.drawn === m.host)
            if turn == 3 { await wait(1.5); await shoot(.console, as: "console-empty") }
            Windows.existing(.console)?.close()
            check("closing the window switches off", await until(3) { !m.isOn })
            await wait(0.5)
        }
    }

    private static func run() async {
        await wait(1.5)
        let m = Machine.shared
        check("opens", Windows.existing(.welcome)?.isVisible == true)
        await shoot(.welcome)
        await reopens()
        guard let disc = ProcessInfo.processInfo.environment["MACSTATION_SELFTEST_DISC"].map({ URL(fileURLWithPath: $0) }) else { return check("a disc to test with", false) }
        m.open(disc)
        Windows.dismiss(.whatsNew)
        check("no error opening", m.error == nil, m.error ?? "")
        check("switched on", m.isOn)
        guard let h = m.host else { return }
        check("runs", await until(5) { h.published.now > UInt64(Station.hz) })
        await wait(3)
        check("at the right speed", abs(h.published.speed - 1) < 0.1, "\(h.published.speed)")
        await loadsLaterStates(h)
        m.toggleSpeed()
        await wait(2)
        check("full speed is faster", h.published.speed > 2, "\(h.published.speed)")
        m.toggleSpeed()
        check("a picture", Set(h.published.picture.pixels).count > 8, "\(Set(h.published.picture.pixels).count) colours")
        if let i = m.renderer?.image(width: 960, height: 720), let png = i.png { try? png.write(to: folder.appendingPathComponent("television.png")) }
        await shoot(.console)

        // Input reaches it.
        AppSettings.shared.padKinds[0] = .dualShock
        _ = InputCenter.shared.key(7, down: true)
        await wait(0.2)
        let held = ((try? await h.answer { ($0.object("hardware")["pads"] as? [JSON])?.first?["buttons"] as? [String] }) ?? nil) ?? []
        check("a key is a button", held == ["cross"], held.joined(separator: ","))
        InputCenter.shared.releaseKeys()

        m.pause()
        await wait(0.1)
        let at = h.published.now
        await wait(0.3)
        check("pauses", h.published.now == at)
        m.quickSave()
        check("saves a state", FileManager.default.fileExists(atPath: m.quickURL(1).path), m.error ?? "")
        m.resume()
        await wait(1)
        m.pause()
        m.quickLoad()
        await wait(0.2)
        check("loads a state", h.published.now == at, "\(h.published.now) and \(at)")
        m.resume()
        await wait(2)
        let before = h.published.now
        m.rewind(1)
        await wait(0.1)
        check("rewinds", h.published.now < before)
        m.showingTimeline = true
        await wait(1)
        await shoot(.console, as: "console-timeline")
        m.showingTimeline = false
        m.resume()

        m.toggleRecording()
        await wait(1.5)
        let movie = m.recording
        m.toggleRecording()
        await wait(1.5)
        let size = movie.flatMap { try? FileManager.default.attributesOfItem(atPath: $0.path)[.size] as? Int } ?? 0
        check("records a movie", size > 10_000, "\(size) bytes")
        m.screenshot()
        check("no error so far", m.error == nil, m.error ?? "")

        await debugger()
        m.resume()
        for w in [Windows.ID.vram, .disc, .library, .bios, .agentSetup, .agentLog, .whatsNew] {
            Windows.open(w)
            await wait(1.2)
            await shoot(w)
            Windows.dismiss(w)
        }
        await cards()
        let classics = LibraryWindow.make(shelf: "Classics")
        classics.present()
        await wait(0.8)
        await shoot(classics, as: "library Classics")
        classics.close()
        for (page, name) in [("general", "settings"), ("picture", "settings Picture"), ("controllers", "settings Controllers"), ("bios", "settings BIOS")] {
            SettingsWindow.show(page)
            await wait(0.8)
            if let d = SettingsWindow.open { await shoot(d, as: name); d.close() } else { check("window \(name)", false) }
            _ = await until(2) { SettingsWindow.open == nil }
        }
        let taken = Commands.all.filter { c in c.keys.contains { !$0.contains(App.key) } }.map { $0.title() }
        check("only the debugger’s menu and full screen take keys without Ctrl", Set(taken) == ["Step Over", "Step Into", "Step Out", "Next Frame", "Step Back", "Run Backwards to Breakpoint", "Full Screen"], "\(taken)")
        check("the library has it", GameLibrary.shared.games.contains { $0.path == disc.path })
        m.switchOff()
        check("switches off", !m.isOn)
        check("resumes where it was", GameLibrary.shared.games.first { $0.path == disc.path }.map { m.hasResume($0.info) } == true)
    }

    /// The cards: what's saved there gets to its file, and what's deleted goes from it.
    private static func cards() async {
        let m = Machine.shared
        guard let h = m.host else { return }
        let name = "Self-test.mcd", file = Machine.cardFolder.appendingPathComponent(name)
        _ = try? Station.command("new_card", ["path": file.path])
        // (A save as a game would write it: the directory's entry, then its block, with an icon.)
        guard var d = try? Data(contentsOf: file) else { return check("makes a card", false) }
        var e = [UInt8](repeating: 0, count: 128)
        e[0] = 0x51; e[5] = 0x20; e[8] = 0xFF; e[9] = 0xFF
        e.replaceSubrange(10..<30, with: Array("BESLES-00000SELFTEST".utf8))
        e[127] = e.reduce(0, ^)
        d.replaceSubrange(128..<256, with: e)
        var b = [UInt8](repeating: 0, count: 8192)
        b.replaceSubrange(0..<4, with: [0x53, 0x43, 0x11, 1])
        b.replaceSubrange(4..<21, with: Array("SAVED BY MYSELF.\0".utf8))
        for i in 1..<16 { let c = UInt16(i * 2) | UInt16(31 - i * 2) << 5 | 0x4000; b[0x60 + i * 2] = UInt8(c & 255); b[0x61 + i * 2] = UInt8(c >> 8) }
        for i in 0..<128 { b[0x80 + i] = UInt8(i / 8 | (15 - i % 8) << 4) }
        d.replaceSubrange(8192..<16384, with: b)
        try? d.write(to: file)
        m.chooseCard(1, name)
        let saves = { () async -> [JSON] in ((try? await m.host?.answer { $0.object("card", ["slot": 2])["saves"] as? [JSON] }) ?? nil) ?? [] }
        check("a card goes in, with what's on it", await saves().count == 1, "\(await saves().first?["title"] ?? "nothing")")
        Windows.open(.cards)
        await wait(1)
        await shoot(.cards)
        _ = h
        Windows.dismiss(.cards)
    }

    private static func debugger() async {
        let m = Machine.shared, d = m.debugger
        Windows.open(.debugger)
        await wait(1)
        m.pause()
        await wait(0.4)
        let pc = d.pc
        check("the debugger has code", d.lines.count > 10 && d.lines.contains { $0.current }, "\(d.lines.count) lines")
        d.step("into")
        check("steps", await until(2) { m.paused && d.pc != pc }, hex8(d.pc))
        let next = d.pc
        await wait(0.3)
        d.goBack("back")
        check("steps back", await until(2) { d.pc == pc }, "\(hex8(d.pc)) and \(hex8(pc))")
        await wait(0.3)
        // By their keys, which only differ by Shift.
        press("step-into", "F7")
        check("F7 steps into", await until(2) { m.paused && d.pc == next }, "\(hex8(d.pc)) and \(hex8(next))")
        await wait(0.3)
        press("step-back", "<Shift>F7")
        check("and ⇧F7 back", await until(2) { m.paused && d.pc == pc }, "\(hex8(d.pc)) and \(hex8(pc))")
        await wait(0.3)
        let then = m.host?.published.now ?? 0
        press("step-frame", "F9")
        check("F9 runs to the next frame", await until(2) { m.paused && m.host?.published.now ?? 0 > then })
        await wait(0.3)
        d.run("add_breakpoint", ["kind": "interrupt", "source": "vblank"])
        m.resume()
        check("stops at a breakpoint", await until(2) { m.paused && m.stopReason != nil && d.breakpoints.first?.hits ?? 0 > 0 }, m.stopReason ?? "")
        await wait(0.4)
        await shoot(.debugger)
        d.run("delete_breakpoint", ["all": true])
        await wait(0.3)
        // The other tabs, in windows of their own, with something in them.
        let sheet = Breakpoints.sheet()
        await wait(0.6)
        await shoot(sheet, as: "debugger Add a Breakpoint")
        sheet.close()
        d.run("add_breakpoint", ["kind": "interrupt", "source": "vblank", "log": "Another picture"])
        d.run("trace", ["on": true])
        d.run("profile", ["on": true])
        for (side, lower, name) in [(1, 2, "GTE and Console"), (2, 1, "Breaks and Log"), (3, 3, "Stack and Trace"), (4, 4, "Hardware and Profile")] {
            let w = DebuggerWindow.make(side: side, lower: lower)
            w.present()
            m.resume()
            await wait(1.2)
            m.pause()
            await wait(0.5)
            await shoot(w, as: "debugger \(name)")
            w.close()
            await wait(0.3)
        }
        d.run("trace", ["on": false])
        d.run("profile", ["on": false])
        d.run("delete_breakpoint", ["all": true])
        await wait(0.3)
        check("no debugger errors", d.error == nil, d.error ?? "")
        Windows.dismiss(.debugger)
    }
}
