import AppKit
import StationKit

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
    private static func shoot(_ id: Windows.ID) {
        guard let w = NSApp.windows.first(where: { $0.identifier?.rawValue.hasPrefix(id.rawValue) == true && $0.isVisible }), let v = w.contentView?.superview ?? w.contentView,
              let r = v.bitmapImageRepForCachingDisplay(in: v.bounds) else { return check("window \(id.rawValue)", false) }
        v.cacheDisplay(in: v.bounds, to: r)
        // Metal's picture isn't in that, so it's drawn again where it goes.
        if id == .console, let tv = television(in: v), let i = Machine.shared.renderer?.image(width: Int(tv.bounds.width * 2), height: Int(tv.bounds.height * 2)) {
            NSGraphicsContext.saveGraphicsState()
            NSGraphicsContext.current = NSGraphicsContext(bitmapImageRep: r)
            var f = tv.convert(tv.safeAreaRect, to: v)
            if v.isFlipped { f.origin.y = v.bounds.height - f.maxY }
            NSGraphicsContext.current?.cgContext.draw(i, in: f)
            NSGraphicsContext.restoreGraphicsState()
        }
        try? r.representation(using: .png, properties: [:])?.write(to: folder.appendingPathComponent("\(id.rawValue).png"))
        check("window \(id.rawValue)", true, "\(Int(w.frame.width))x\(Int(w.frame.height))")
    }

    private static func television(in v: NSView) -> ConsoleMTKView? {
        v as? ConsoleMTKView ?? v.subviews.lazy.compactMap { television(in: $0) }.first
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

    private static func press(_ code: UInt16, _ character: Int, shift: Bool = false, in id: Windows.ID) {
        guard let w = NSApp.windows.first(where: { $0.identifier?.rawValue.hasPrefix(id.rawValue) == true && $0.isVisible }) else { return check("there's a window for the key", false, id.rawValue) }
        if !w.isKeyWindow { w.makeKeyAndOrderFront(nil) }
        let c = String(UnicodeScalar(UInt32(character))!)
        if let e = NSEvent.keyEvent(with: .keyDown, location: .zero, modifierFlags: shift ? [.function, .shift] : .function, timestamp: ProcessInfo.processInfo.systemUptime, windowNumber: w.windowNumber, context: nil, characters: c, charactersIgnoringModifiers: c, isARepeat: false, keyCode: code) { NSApp.postEvent(e, atStart: false) }
    }

    static func start() {
        Task {
            await run()
            check("finished", true)
            NSApp.terminate(nil)
        }
    }

    /// Closing the window and switching on again: it's the new console that's to be seen.
    private static func reopens() async {
        let m = Machine.shared
        let window = { NSApp.windows.first { $0.identifier?.rawValue.hasPrefix(Windows.ID.console.rawValue) == true && $0.isVisible } }
        for turn in 1...3 {
            Windows.open(.console)
            m.switchOn()
            await wait(1)
            let r = window()?.contentView.flatMap { television(in: $0) }?.renderer, n = r?.draws ?? 0
            await wait(1)
            check("the window's drawn, opening \(turn)", (r?.draws ?? 0) - n > 20, "\((r?.draws ?? 0) - n) a second")
            check("with what's running, opening \(turn)", m.host != nil && r != nil && r === m.renderer && r?.host === m.host)
            window()?.performClose(nil)
            check("closing the window switches off", await until(3) { !m.isOn })
            await wait(0.5)
        }
    }

    private static func run() async {
        await wait(1.5)
        let m = Machine.shared
        check("opens", NSApp.windows.contains { $0.isVisible }, NSApp.windows.map { "\($0.identifier?.rawValue ?? "-") \($0.isVisible)" }.joined(separator: ", "))
        shoot(.welcome)
        await reopens()
        guard let disc = ProcessInfo.processInfo.environment["MACSTATION_SELFTEST_DISC"].map({ URL(fileURLWithPath: $0) }) else { return check("a disc to test with", false) }
        m.open(disc)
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
        shoot(.console)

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

        m.toggleRecording()
        await wait(1.5)
        let movie = m.recording
        m.toggleRecording()
        await wait(1.5)
        let size = movie.flatMap { try? FileManager.default.attributesOfItem(atPath: $0.path)[.size] as? Int } ?? 0
        check("records a movie", size > 10_000, "\(size) bytes")
        m.screenshot()
        check("no error so far", m.error == nil, m.error ?? "")

        Windows.open(.debugger)
        await wait(1)
        m.pause()
        await wait(0.4)
        let d = m.debugger, pc = d.pc
        check("the debugger has code", d.lines.count > 10 && d.lines.contains { $0.current }, "\(d.lines.count) lines")
        d.step("into")
        check("steps", await until(2) { m.paused && d.pc != pc }, hex8(d.pc))
        let next = d.pc
        await wait(0.3)
        d.goBack("back")
        check("steps back", await until(2) { d.pc == pc }, "\(hex8(d.pc)) and \(hex8(pc))")
        await wait(0.3)
        // By their keys, which only differ by Shift. (Not with the screen locked, when the app can't come to the front.)
        NSApp.activate()
        await wait(0.3)
        press(98, NSF7FunctionKey, in: .debugger)
        check("F7 steps into", await until(2) { m.paused && d.pc == next }, "\(hex8(d.pc)) and \(hex8(next)), \(NSApp.isActive ? "in front" : "not in front")")
        await wait(0.3)
        press(98, NSF7FunctionKey, shift: true, in: .debugger)
        check("and ⇧F7 back", await until(2) { m.paused && d.pc == pc }, "\(hex8(d.pc)) and \(hex8(pc))")
        await wait(0.3)
        let then = m.host?.published.now ?? 0
        press(101, NSF9FunctionKey, in: .debugger)
        check("F9 runs to the next frame", await until(2) { m.paused && m.host?.published.now ?? 0 > then })
        await wait(0.3)
        d.run("add_breakpoint", ["kind": "interrupt", "source": "vblank"])
        m.resume()
        check("stops at a breakpoint", await until(2) { m.paused && m.stopReason != nil && d.breakpoints.first?.hits ?? 0 > 0 }, m.stopReason ?? "")
        d.run("delete_breakpoint", ["all": true])
        await wait(0.3)
        check("no debugger errors", d.error == nil, d.error ?? "")
        shoot(.debugger)
        m.resume()
        for w in [Windows.ID.vram, .cards, .disc, .library, .bios, .agentSetup, .agentLog, .whatsNew] {
            Windows.open(w)
            await wait(1.2)
            shoot(w)
        }
        check("the library has it", GameLibrary.shared.games.contains { $0.path == disc.path })
        m.switchOff()
        check("switches off", !m.isOn)
        check("resumes where it was", m.hasResume(GameLibrary.shared.games.first { $0.path == disc.path }!.info))
    }
}
