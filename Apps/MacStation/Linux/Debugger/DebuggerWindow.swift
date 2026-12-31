import StationKit
import CGtk
import Foundation

@MainActor
enum DebuggerWindow {
    private static var m: Machine { .shared }
    private static var d: DebuggerModel { m.debugger }

    static func make() -> Window { make(side: 0, lower: 0) }
    /// With one of the tabs at the side in front, and one of those below.
    static func make(side: Int, lower: Int) -> Window {
        let (first, second) = (side, lower)
        let lower = Tabs([("Memory", MemoryView().box), ("Log", LogView.make()), ("Console", ConsoleTextView.make()), ("Trace", TraceView.make()), ("Profile", ProfileView.make())], selected: second) { n in
            (d.wantsTrace, d.wantsProfile) = (n == 3, n == 4)
            if n > 2 { d.refresh() }
        }
        let bottom = Box(.vertical) { lower.group.align(horizontal: GTK_ALIGN_CENTER).margin(8); lower.stack }.size(height: 180)
        let left = Paned(.vertical, start: CodeView().box.size(height: 200), end: bottom, position: 430)
        let side = Tabs([("CPU", Registers.make()), ("GTE", Registers.gte()), ("Breaks", Breakpoints.make()), ("Stack", CallStack.make()), ("Hardware", HardwareView.make())], selected: first) { n in
            (d.wantsGTE, d.wantsHardware) = (n == 1, n == 4)
            if n == 1 || n == 4 { d.refresh() }
        }
        let right = Box(.vertical) { side.group.align(horizontal: GTK_ALIGN_CENTER).margin(8); Separator(); side.stack }.size(width: 350)
        let split = Paned(.horizontal, start: left, end: right, position: 760).resizes(start: true, end: false).expand()

        let title = WindowTitle("Debugger")
        let w = toolWindow("Debugger", 1120, 780, header: toolbar(title), split)
        w.minimumSize(width: 900, height: 560)
        w.track { title.subtitle = m.isOn ? m.stopReason ?? (m.paused ? "Paused" : "Running") : "The console’s off"; split.isEnabled = m.isOn }
        w.track { if let e = d.error { MainLoop.after(0) { d.error = nil; Ask.tell("Debugger", e) } } }
        w.track { _ = m.timesOn; MainLoop.after(0) { d.refresh(follow: true) } }
        d.watchers += 1
        (d.wantsGTE, d.wantsHardware, d.wantsTrace, d.wantsProfile) = (first == 1, first == 4, second == 3, second == 4)
        d.refresh(follow: true)
        w.onDestroy { d.watchers -= 1; (d.wantsTrace, d.wantsProfile, d.wantsGTE, d.wantsHardware) = (false, false, false, false) }
        return w
    }

    private static func toolbar(_ title: WindowTitle) -> HeaderBar {
        let bar = HeaderBar(title: title)
        func button(_ icon: String, _ help: String, _ id: String) -> Button { Button(icon: icon).action("app." + id).tooltip(help) }
        let go = button("media-playback-start-symbolic", "Continue", "pause")
        go.track { go.iconName = m.paused ? "media-playback-start-symbolic" : "media-playback-pause-symbolic"; go.tooltip(m.paused ? "Continue" : "Pause") }
        for b in [button("media-skip-backward-symbolic", "Run backwards to the last breakpoint (Shift+F5)", "run-back"), button("edit-undo-symbolic", "Back one instruction (Shift+F7)", "step-back"), go,
                  button("edit-redo-symbolic", "Step over calls (F6)", "step-over"), button("go-bottom-symbolic", "One instruction (F7)", "step-into"), button("go-top-symbolic", "Run until this function returns (F8)", "step-out"),
                  button("media-skip-forward-symbolic", "Run to the next frame (F9)", "step-frame")] { bar.start(b) }
        bar.start(MenuButton(icon: "view-more-symbolic", menu: Menu { MenuSection { Commands.items("step-line-over", "step-line") }; MenuSection { Commands.items(steps[0], steps[1]) } }).tooltip("Other ways to step"))
        bar.end(button("video-display-symbolic", "Look at video memory", "video-memory"))
        let symbols = MenuButton(icon: "user-bookmarks-symbolic").tooltip("Symbols")
        Commands.live(symbols, { [MenuSection(d.symbolCount == 0 ? "None loaded" : "\(d.symbolCount) loaded") { Commands.items("load-symbols", "forget-symbols") }] }) { symbols.menu = $0 }
        bar.end(symbols).end(Button(icon: "find-location-symbolic") { d.show(d.pc) }.tooltip("Show where it is"))
        return bar
    }
    private static let steps = ["step-scanline", "step-interrupt"]

    /// "Go to": an address, symbol or expression.
    static func goField(_ prompt: String, _ go: @escaping @MainActor (UInt32) -> Void) -> Entry {
        let e = Entry(placeholder: prompt).monospace()
        e.onActivate { if !e.text.isEmpty { d.go(e.text) { a in MainActor.assumeIsolated { go(a) } } } }
        return e.expand(horizontal: true)
    }
}

/// Colours for code, that can be read over light or dark.
enum Ink {
    static let red = Paint(0.88, 0.22, 0.24), orange = Paint(0.86, 0.50, 0.08), green = Paint(0.20, 0.62, 0.30), blue = Paint(0.24, 0.50, 0.92), teal = Paint(0.10, 0.60, 0.62), purple = Paint(0.62, 0.38, 0.84), pink = Paint(0.94, 0.40, 0.66), cyan = Paint(0.25, 0.75, 0.90)
}

/// Lines of writing that only draw what's in sight, and scroll by the line.
@MainActor
class LinesView {
    static let font = "Monospace 9"
    let area: DrawingArea, row = 19.0
    /// How wide a letter is.
    private(set) var letter = 7.2
    var d: DebuggerModel { Machine.shared.debugger }
    init() {
        weak var me: LinesView?
        area = DrawingArea { c, w, h in
            guard let me else { return }
            me.letter = c.measure("0000000000", font: Self.font).width / 10
            me.draw(c, w, h)
        }
        area.focusable(true).expand().keep(self)
        me = self
        area.object.onSize("resize") { _, h in me?.sized(Double(h)) }
        let scroll = ScrollController(GTK_EVENT_CONTROLLER_SCROLL_VERTICAL)
        var left = 0.0
        scroll.onScroll { _, dy in
            // (A wheel's notch is 1; a touchpad's many little ones.)
            left += dy * 3
            let n = Int(left.rounded(.towardZero))
            if n != 0 { left -= Double(n); me?.scrolled(n) }
            return true
        }
        area.add(scroll)
        let keys = KeyController()
        keys.onPressed { v, _, s in s.rawValue & (GDK_CONTROL_MASK.rawValue | GDK_ALT_MASK.rawValue) == 0 && me?.pressed(Int32(v)) ?? false }
        area.add(keys)
        area.onClick { n, x, y in me?.area.grabFocus(); me?.clicked(Int(n), x, y) }
        area.onContextClick { x, y in me?.menu(x, y) }
    }
    func put(_ c: Cairo, _ s: String, _ x: Double, _ y: Double, bold: Bool = false) { c.text(s, x: x, y: y + 2, font: bold ? "Monospace Bold 9" : Self.font) }
    func draw(_ c: Cairo, _ w: Double, _ h: Double) {}
    func sized(_ h: Double) {}
    func scrolled(_ n: Int) {}
    func pressed(_ key: Int32) -> Bool { false }
    func clicked(_ n: Int, _ x: Double, _ y: Double) {}
    func menu(_ x: Double, _ y: Double) {}
}

// MARK: - Disassembly

@MainActor
final class CodeView: LinesView {
    private var selected: UInt32? { didSet { area.queueDraw() } }
    private var places: [(y: Double, line: DebuggerModel.Line)] = []
    private(set) lazy var box: Box = {
        let go = DebuggerWindow.goField("Go to an address, symbol or expression: main, ra, 0x80010000") { [unowned self] in d.top = $0 & ~3; selected = $0 & ~3 }
        return Box(.vertical) { go.margin(8); Separator(); area }.style("view")
    }()
    override init() {
        super.init()
        area.track { [unowned self] in _ = (d.lines, d.inDelaySlot, d.hottest); keepCurrent(); area.queueDraw() }
        // (Its keys are the arrows, so it has the keyboard to begin with, and not the field above.)
        area.onMap { [unowned self] in MainLoop.after(0) { [weak self] in self?.area.grabFocus() } }
    }
    /// Where it's stopped, if this has seen to that being in view.
    private var stopped: UInt32?
    /// (An instruction can have its source and a symbol above it, so what's a third of the way down by instructions can be off the bottom.)
    private func keepCurrent() {
        guard Machine.shared.paused else { stopped = nil; return }
        guard let i = d.lines.firstIndex(where: \.current), stopped != d.lines[i].address else { return }
        stopped = d.lines[i].address
        let tall = d.lines[...i].map { 1 + ($0.file != nil && $0.line != nil ? 1 : 0) + ($0.symbol != nil ? 1 : 0) }
        guard tall.reduce(0, +) > d.rows else { return }
        var from = i, used = tall[i]
        while from > 0, used + tall[from - 1] <= d.rows * 2 / 3 { from -= 1; used += tall[from] }
        d.top = d.lines[from].address
    }
    override func sized(_ h: Double) { d.rows = max(4, Int(h / row)) }
    override func scrolled(_ n: Int) { d.top = d.top &+ UInt32(bitPattern: Int32(n * 4)) }

    private static func colour(_ s: String) -> Paint? {
        if s.hasPrefix("j") || s.hasPrefix("b") { return Ink.blue }
        return s.hasPrefix("syscall") || s.hasPrefix("rfe") ? Ink.red : nil
    }

    override func draw(_ c: Cairo, _ w: Double, _ h: Double) {
        var y = 0.0
        places = []
        for l in d.lines {
            if y > h { break }
            if let f = l.file, let n = l.line {
                let s = "\((f as NSString).lastPathComponent):\(n)"
                c.foreground(of: area, alpha: 0.4); put(c, s, 34, y)
                c.paint(Ink.green); put(c, (d.source(f, n) ?? "").replacingOccurrences(of: "\t", with: "    "), 42 + Double(s.count) * letter, y)
                y += row
            }
            if let s = l.symbol { c.paint(Ink.purple); put(c, s + ":", 34, y, bold: true); y += row }
            places.append((y, l))
            if l.current || selected == l.address { if l.current { c.accent(alpha: 0.2) } else { c.foreground(of: area, alpha: 0.1) }; c.rectangle(24, y, w, row); c.fill() }
            // How much time was spent here, when profiling.
            if l.cycles > 0 { c.paint(Ink.orange, 0.12 + 0.55 * log(Double(l.cycles + 1)) / log(Double(d.hottest + 2))) } else { c.foreground(of: area, alpha: 0.04) }
            c.rectangle(0, y, 24, row); c.fill()
            if l.breakpoint != nil { c.paint(Ink.red, l.breakpointEnabled ? 1 : 0.35); c.circle(12, y + row / 2, radius: 6); c.fill() }
            if l.current {
                if l.breakpoint == nil { c.accent() } else { c.color(1, 1, 1) }
                c.move(9, y + row / 2 - 4); c.line(16, y + row / 2); c.line(9, y + row / 2 + 4); c.fill()
            }
            var x = 34.0
            let say = { (s: String, columns: Int) in self.put(c, s, x, y, bold: l.current && columns == 0); x += Double(max(columns, s.count) + (columns == 0 ? 1 : 2)) * self.letter }
            c.foreground(of: area, alpha: 0.6); say(hex8(l.address), 8)
            c.foreground(of: area, alpha: 0.4); say(hex8(l.op), 8)
            if let k = Self.colour(l.text) { c.paint(k) } else { c.foreground(of: area, alpha: l.text.hasPrefix("nop") ? 0.6 : 1) }
            say(l.text, 0)
            if let n = l.note { c.paint(Ink.teal); say("; \(n)", 0) }
            if l.current, d.inDelaySlot { c.paint(Ink.orange); say("; delay slot", 0) }
            y += row
        }
    }
    private func line(at y: Double) -> DebuggerModel.Line? { places.first { y >= $0.y && y < $0.y + row }?.line }

    override func clicked(_ n: Int, _ x: Double, _ y: Double) {
        guard let l = line(at: y) else { return }
        if x < 24 { return d.toggleBreakpoint(l) }
        selected = l.address
        if n == 2 { change(l) }
    }
    override func pressed(_ key: Int32) -> Bool {
        guard key == GDK_KEY_Up || key == GDK_KEY_Down else { return false }
        let a = (selected ?? d.pc) &+ UInt32(bitPattern: key == GDK_KEY_Up ? -4 : 4)
        selected = a
        d.show(a)
        return true
    }
    private func change(_ l: DebuggerModel.Line) {
        Ask.words("Change the instruction at \(hex8(l.address))", "It’s changed in memory only. Separate several with semicolons.", l.text, "C_hange") { [self] in d.patch(l.address, $0) }
    }
    override func menu(_ x: Double, _ y: Double) {
        guard let l = line(at: y) else { return }
        let d = d
        var items: [(String, (@MainActor () -> Void)?)] = [("Run to Here", { d.step("to", ["address": l.address]) }), (l.breakpoint == nil ? "Add Breakpoint" : "Remove Breakpoint", { d.toggleBreakpoint(l) }),
                                                          ("Continue from Here", { d.setRegister("pc", "\(l.address)") }), ("", nil)]
        if let t = l.target { items.append(("Go to \(hex8(t))", { d.top = t; self.selected = t })) }
        items += [("Show in Memory", { d.memoryTop = l.address & ~15 }), ("Change Instruction…", { self.change(l) }), ("Replace with nop", { d.patch(l.address, "nop") }), ("", nil),
                  ("Copy", { Clipboard.setText("\(hex8(l.address))  \(hex8(l.op))  \(l.text)") })]
        contextMenu(area, x, y, items)
    }
}

// MARK: - Memory

@MainActor
final class MemoryView: LinesView {
    private var selected: Int? { didSet { watch.isVisible = selected != nil; area.queueDraw() } }
    private var typed = "" { didSet { area.queueDraw() } }
    private let watch = Button("Watch").tooltip("Stop when this byte’s written")
    static let jumps = [("Main memory", "0x80000000"), ("Programs start here", "0x80010000"), ("Scratchpad", "0x1F800000"), ("BIOS", "0xBFC00000"), ("Stack", "sp")]
    private(set) lazy var box: Box = {
        let go = DebuggerWindow.goField("Go to an address or expression") { [unowned self] in d.memoryTop = $0 & ~15; selected = Int($0 & 15) }
        let list = Box(.vertical), popover = Popover(list), jump = MenuButton(label: "Jump")
        for (n, a) in Self.jumps { list.append(Button(child: Label(n).xalign(0)) { [unowned self] in jump.popdown(); d.go(a) { a in MainActor.assumeIsolated { self.d.memoryTop = a & ~15 } } }.style("flat")) }
        gtk_menu_button_set_popover(cast(jump.widget), popover.widget)
        watch.isVisible = false
        watch.onClicked { [unowned self] in if let i = selected { d.run("add_breakpoint", ["kind": "write", "address": d.memoryTop &+ UInt32(i), "length": 1]) } }
        return Box(.vertical) { Box(.horizontal, spacing: 8) { go; jump; watch }.margin(bottom: 8, start: 8, end: 8); area }.style("view")
    }()
    override init() {
        super.init()
        area.track { [unowned self] in _ = (d.memory, d.memoryTop, d.memoryChanged); area.queueDraw() }
    }
    private func move(_ n: Int) { d.memoryTop = d.memoryTop &+ UInt32(bitPattern: Int32(n)) }
    override func sized(_ h: Double) { d.memoryRows = max(1, Int(h / row)) }
    override func scrolled(_ n: Int) { move(n * 16); selected = nil }
    private var left: Double { 10 + letter * 11 }
    private func x(_ i: Int) -> Double { left + Double(i) * letter * 3 + Double(i / 4) * 6 }

    override func draw(_ c: Cairo, _ w: Double, _ h: Double) {
        let m = d.memory
        for r in 0..<m.count / 16 {
            let y = Double(r) * row
            c.foreground(of: area, alpha: 0.6)
            put(c, hex8(d.memoryTop &+ UInt32(r * 16)), 10, y)
            put(c, String(m[(r * 16)..<(r * 16 + 16)].map { (32..<127).contains($0) ? Character(UnicodeScalar($0)) : "·" }), x(16) + 6, y)
            for i in r * 16..<r * 16 + 16 {
                if selected == i { c.accent(alpha: 0.35); c.rectangle(x(i % 16) - letter / 2, y, letter * 3, row); c.fill() }
                if d.memoryChanged.contains(i) { c.paint(Ink.red) } else { c.foreground(of: area, alpha: m[i] == 0 ? 0.4 : 1) }
                put(c, selected == i && !typed.isEmpty ? typed + "_" : String(format: "%02X", m[i]), x(i % 16), y)
            }
        }
    }
    override func clicked(_ n: Int, _ px: Double, _ y: Double) {
        let i = Int(y / row) * 16 + ((0..<16).last { px >= x($0) - letter / 2 } ?? 0)
        if d.memory.indices.contains(i) { selected = i; typed = "" }
    }
    override func pressed(_ key: Int32) -> Bool {
        guard let i = selected else { return false }
        if let by = [GDK_KEY_Left: -1, GDK_KEY_Right: 1, GDK_KEY_Up: -16, GDK_KEY_Down: 16][key] {
            typed = ""
            if d.memory.indices.contains(i + by) { selected = i + by } else { move(by < 0 ? -16 : 16) }
            return true
        }
        guard let u = UnicodeScalar(gdk_keyval_to_unicode(UInt32(key))), Character(u).isHexDigit else { return false }
        typed += String(Character(u)).uppercased()
        if typed.count == 2, let v = UInt8(typed, radix: 16) {
            d.write(d.memoryTop &+ UInt32(i), v)
            typed = ""
            if i + 1 < d.memory.count { selected = i + 1 }
        }
        return true
    }
}

// MARK: - Logs, trace and profile

/// A table that's asked to be up to date very often, and only is when there's something new.
@MainActor
private func keepUp<T>(_ t: Table, _ s: ScrolledWindow, toEnd: Bool, _ rows: @escaping () -> [T], same: @escaping (T, T) -> Bool, _ take: @escaping ([T]) -> Void) {
    var old: [T] = []
    t.track {
        let new = rows()
        guard new.count != old.count || !zip(new, old).allSatisfy(same) else { return }
        old = new
        take(new)
        t.reload(count: new.count)
        if toEnd { s.scrollToEnd() }
    }
}

@MainActor
private enum LogView {
    static func make() -> Widget {
        let d = Machine.shared.debugger, t = Table(), s = ScrolledWindow(t).expand()
        var l: [DebuggerModel.LogLine] = []
        t.column("Seconds", width: 100, monospace: true, alignRight: true) { l[$0].seconds.formatted(.number.precision(.fractionLength(4))) }
        t.column("Message", expand: true, monospace: true) { l[$0].text }
        keepUp(t, s, toEnd: true, { d.log }, same: { $0.id == $1.id }) { l = $0 }
        let none = StatusPage(title: "Nothing logged", description: "Give a breakpoint a message, and it’s written here instead of stopping.").compact()
        let clear = Button("Clear") { d.clearLogs() }.align(horizontal: GTK_ALIGN_END, vertical: GTK_ALIGN_END).margin(12)
        let o = Overlay(s) { none; clear }
        o.track { none.isVisible = d.log.isEmpty; clear.isVisible = !d.log.isEmpty }
        return o
    }
}

/// What programs print.
@MainActor
private enum ConsoleTextView {
    static func make() -> Widget {
        let d = Machine.shared.debugger, text = Label("", style: "mono").xalign(0).wrap().selectable().focusable(false).align(vertical: GTK_ALIGN_START).margin(8), s = ScrolledWindow(text).expand()
        let none = StatusPage(title: "Nothing printed", description: "What programs print with printf, which a real console kept to itself.").compact()
        let o = Overlay(s) { none }
        o.track {
            none.isVisible = d.tty.isEmpty
            if text.text != d.tty { text.text = d.tty; s.scrollToEnd() }
        }
        return o
    }
}

@MainActor
private enum TraceView {
    static func make() -> Widget {
        let d = Machine.shared.debugger, t = Table(), s = ScrolledWindow(t).expand()
        var l: [DebuggerModel.Traced] = []
        t.column("Address", width: 90, monospace: true) { hex8(l[$0].address) }
        t.column("Instruction", width: 230, monospace: true) { l[$0].text }
        t.column("Did", width: 150, monospace: true) { l[$0].effect }
        t.column("Place", expand: true, monospace: true) { l[$0].place }
        t.onActivate { d.show(l[$0].address) }
        keepUp(t, s, toEnd: true, { d.trace }, same: { $0.address == $1.address && $0.effect == $1.effect }) { l = $0 }
        let on = CheckButton("Record every instruction") { if $0 != d.tracing { d.run("trace", ["on": $0]) } }.align(horizontal: GTK_ALIGN_CENTER)
        on.track { on.isOn = d.tracing }
        return Box(.vertical, spacing: 6) { on; s }
    }
}

@MainActor
private enum ProfileView {
    static func make() -> Widget {
        let d = Machine.shared.debugger, t = Table(), s = ScrolledWindow(t).expand()
        var l: [DebuggerModel.Hot] = []
        t.column("Time", width: 70, alignRight: true) { l[$0].percent.formatted(.number.precision(.fractionLength(1))) + "%" }
        t.column("", width: 170, monospace: true) { String(repeating: "█", count: Int((l[$0].percent / 6).rounded(.up))) }
        t.column("Function", expand: true, monospace: true) { l[$0].name }
        t.onActivate { d.show(l[$0].address) }
        keepUp(t, s, toEnd: false, { d.profile }, same: { $0.address == $1.address && $0.percent == $1.percent }) { l = $0 }
        let on = CheckButton("Count where the time goes") { if $0 != d.profiling { d.run("profile", ["on": $0]) } }
        on.track { on.isOn = d.profiling }
        return Box(.vertical, spacing: 6) { Box(.horizontal, spacing: 12) { on; Button("Start Again") { d.run("profile", ["clear": true]) } }.align(horizontal: GTK_ALIGN_CENTER); s }
    }
}

// MARK: - The side

@MainActor
private enum Registers {
    private static var d: DebuggerModel { Machine.shared.debugger }
    /// Some registers, two to a line: made once, as there are always the same ones.
    static func grid(_ title: String, editable: Bool = true, _ registers: @escaping () -> [DebuggerModel.Register]) -> Widget {
        let g = Grid(rowSpacing: 2, columnSpacing: 10)
        var values: [(name: String, label: Label)] = []
        func change(_ n: String) {
            guard let r = registers().first(where: { $0.name == n }) else { return }
            Ask.words("Change \(n)", nil, "0x" + hex8(r.value), "C_hange") { d.setRegister(n, $0) }
        }
        g.track {
            let all = registers()
            if all.map(\.name) != values.map(\.name) {
                g.removeAll()
                values = all.enumerated().map { i, r in
                    let v = Label("", style: "mono").xalign(0).expand(horizontal: true), n = r.name
                    v.onClick { c, _, _ in if c == 2, editable { change(n) } }
                    v.onContextClick { x, y in
                        guard let r = registers().first(where: { $0.name == n }) else { return }
                        contextMenu(v, x, y, [("Show in Memory", { d.memoryTop = r.value & ~15 }), ("Show in Disassembly", { d.show(r.value) })] + (editable ? [("Change…", { change(n) })] : []))
                    }
                    g.attach(Label(n, style: "mono", "dim-label").xalign(0).widthChars(5), column: Int32(i % 2 * 2), row: Int32(i / 2)).attach(v, column: Int32(i % 2 * 2 + 1), row: Int32(i / 2))
                    return (n, v)
                }
            }
            for (r, v) in zip(all, values) {
                v.label.text = hex8(r.value)
                v.label.setStyle("changed", r.changed)
                v.label.tooltip("\(Int32(bitPattern: r.value))")
            }
        }
        return Box(.vertical, spacing: 6) { Label(title, style: "heading").xalign(0); g }
    }
    private static func page(_ w: Widget) -> Widget { ScrolledWindow(w.margin(14), horizontal: GTK_POLICY_NEVER) }

    static func make() -> Widget {
        let cause = Label("", style: "numeric")
        cause.track { cause.text = d.cause }
        return page(Box(.vertical, spacing: 14) {
            grid("Now") { d.special }
            grid("Registers") { d.general }
            grid("System", editable: false) { d.cop0 }
            Box(.horizontal, spacing: 8) { Label("Last cause", style: "dim-label").xalign(0).expand(horizontal: true); cause }
        })
    }
    /// The geometry engine's.
    static func gte() -> Widget {
        page(Box(.vertical, spacing: 14) {
            grid("Data") { d.gteData }
            grid("Control") { d.gteControl }
        })
    }
}

@MainActor
private enum CallStack {
    static func make() -> Widget {
        let d = Machine.shared.debugger, l = ListBox()
        var all: [DebuggerModel.Frame] = [], shown = ""
        l.track {
            all = d.stack
            let now = all.map { "\($0.pc) \($0.name)" }.joined()
            guard now != shown else { return }
            shown = now
            l.set(all.map { f in
                ActionRow(f.name, subtitle: [hex8(f.pc), f.file.map { "\(($0 as NSString).lastPathComponent):\(f.line ?? 0)" } ?? ""].filter { !$0.isEmpty }.joined(separator: "  ")).style("mono").onActivated {}
            })
        }
        l.onActivate { if all.indices.contains($0) { d.show(all[$0].pc) } }
        return ScrolledWindow(l)
    }
}

@MainActor
enum Breakpoints {
    private static var d: DebuggerModel { Machine.shared.debugger }
    static func make() -> Widget {
        let l = ListBox(), clear = Button("Delete All") { d.run("delete_breakpoint", ["all": true]) }
        l.track {
            clear.isEnabled = !d.breakpoints.isEmpty
            l.set(d.breakpoints.map(row))
        }
        l.placeholder(StatusPage(title: "No breakpoints", description: "Click beside an instruction, or add one for memory, an exception, an interrupt or a BIOS call.").compact())
        return Box(.vertical) { ScrolledWindow(l, horizontal: GTK_POLICY_NEVER).expand(); Separator(); Box(.horizontal) { Button("Add…") { sheet() }.align(horizontal: GTK_ALIGN_START).expand(horizontal: true); clear }.expand(horizontal: true, vertical: false).margin(8) }
    }
    private static func row(_ b: DebuggerModel.Breakpoint) -> Widget {
        let r = ActionRow(b.place, subtitle: details(b)).style("mono")
            .prefix(CheckButton("", isOn: b.enabled) { if $0 != b.enabled { d.run("update_breakpoint", ["id": b.id, "enabled": $0]) } }.align(vertical: GTK_ALIGN_CENTER))
            .suffix(Label("\(b.hits)", style: "count").align(vertical: GTK_ALIGN_CENTER).tooltip("Times it’s been met"))
        r.onClick { n, _, _ in if n == 2 { sheet(b) } }
        r.onContextClick { x, y in
            contextMenu(r, x, y, [("Edit…", { sheet(b) })] + (b.kind == "execute" ? [("Show", { d.show(b.address) })] : []) + [("Delete", { d.run("delete_breakpoint", ["id": b.id]) })])
        }
        return r
    }
    private static func details(_ b: DebuggerModel.Breakpoint) -> String {
        var s = [["execute": "When run", "read": "When read", "write": "When written", "access": "When used", "exception": "Exception", "interrupt": "Interrupt", "bios": "BIOS call"][b.kind] ?? b.kind]
        if !b.condition.isEmpty { s.append("if \(b.condition)") }
        if !b.log.isEmpty { s.append("logs “\(b.log)”") }
        if b.ignore > 0 { s.append("skips \(b.ignore)") }
        return s.joined(separator: " · ")
    }

    private static let kinds = [("execute", "An instruction runs"), ("write", "Memory’s written"), ("read", "Memory’s read"), ("access", "Memory’s read or written"), ("exception", "The CPU takes an exception"),
                                ("interrupt", "There’s an interrupt"), ("bios", "The BIOS is called")]

    @discardableResult
    static func sheet(_ editing: DebuggerModel.Breakpoint? = nil) -> Dialog {
        var kind = "execute", changed: @MainActor () -> Void = {}
        let done = Button(editing == nil ? "Add" : "Change").style("suggested-action"), cancel = Button("Cancel")
        let address = EntryRow("Address, symbol or expression") { _ in changed() }, length = SpinRow("Bytes", value: 4, range: 1...65536)
        let which = EntryRow("Which: vblank, gpu, cdrom, dma, timer0…", text: "vblank")
        let what = ComboRow("Stop when", items: kinds.map(\.1)) { kind = kinds[$0].0; changed() }
        linux_preferences_combo_row_full_labels(cast(what.widget))
        let condition = EntryRow("Only if, such as a0 == 3 && [0x80010000] > 5", text: editing?.condition ?? ""), log = EntryRow("Log instead of stopping, such as score is {[score]}", text: editing?.log ?? "")
        let ignore = SpinRow("Skip the first", value: Double(editing?.ignore ?? 0), range: 0...100_000)
        func update() {
            let placed = ["execute", "read", "write", "access"].contains(kind)
            address.isVisible = placed
            which.isVisible = kind == "interrupt"
            length.isVisible = ["read", "write", "access"].contains(kind)
            done.isEnabled = editing != nil || !placed || !address.text.isEmpty
        }
        changed = update
        update()
        let page = PreferencesPage {
            if editing == nil { PreferencesGroup { what; which; address; length } }
            PreferencesGroup { condition; log; ignore }
        }
        let sheet = Dialog(title: editing == nil ? "Add a Breakpoint" : "Change a Breakpoint", content: ToolbarView(content: page).top(HeaderBar().showsWindowButtons(start: false, end: false).start(cancel).end(done)), width: 480)
        cancel.onClicked { sheet.close() }
        done.onClicked {
            var a: JSON = ["condition": condition.text, "log": log.text, "ignore": Int(ignore.value)]
            if let e = editing { a["id"] = e.id; d.run("update_breakpoint", a) } else {
                a["kind"] = kind
                if kind == "interrupt" { if !which.text.isEmpty { a["source"] = which.text } } else if ["execute", "read", "write", "access"].contains(kind) { a["address"] = address.text }
                if ["read", "write", "access"].contains(kind) { a["length"] = Int(length.value) }
                d.run("add_breakpoint", a)
            }
            sheet.close()
        }
        sheet.defaultWidget(done)
        sheet.present(over: Windows.existing(.debugger))
        return sheet
    }
}

/// What the chips are up to.
@MainActor
private enum HardwareView {
    private static var d: DebuggerModel { Machine.shared.debugger }
    private static func numbers(_ v: Any?) -> String { (v as? [Int] ?? []).map(String.init).joined(separator: ", ") }

    static func make() -> Widget {
        let facts = FactsView(), rest = FactsView(), busy = ProgressBar(), percent = Label("", style: "numeric")
        busy.expand(horizontal: true).align(vertical: GTK_ALIGN_CENTER)
        let box = Box(.vertical, spacing: 16) {
            Box(.vertical, spacing: 5) { Label("Interrupts", style: "heading").xalign(0); interrupts() }
            Box(.vertical, spacing: 5) { facts.box; Box(.horizontal, spacing: 12) { Label("Drawing time", style: "dim-label"); busy; percent } }
            rest.box
            Box(.vertical, spacing: 5) { Label("Voices", style: "heading").xalign(0); voices() }
        }
        box.track {
            _ = d.hardwareNumber
            let h = d.hardware, g = h["gpu"] as? JSON ?? [:], cd = h["cdrom"] as? JSON ?? [:], last = g["lastFrame"] as? JSON ?? [:]
            let number = { (d: JSON, k: String) in d[k] as? Int ?? 0 }
            facts.show([Facts("Graphics", [
                ("Picture", "\(number(g, "width")) × \(number(g, "height"))\(g["interlaced"] as? Bool == true ? " interlaced" : ""), \(g["pal"] as? Bool == true ? "PAL" : "NTSC")"),
                ("Scanline", "\(number(g, "scanline")) of \(number(g, "lines"))"),
                ("Drawing in", numbers(g["drawArea"])),
                ("Texture page", "\(numbers(g["texturePage"])), \(number(g, "textureDepth"))-bit"),
                ("Last frame", "\(number(last, "polygons")) polygons, \(number(last, "rectangles")) sprites, \(number(last, "lines")) lines"),
            ])])
            let part = Double(number(last, "busyCycles")) / (Station.hz * 11 / 7 / max(1, g["refresh"] as? Double ?? 60))
            busy.fraction = min(1, part)
            percent.text = "\(Int(part * 100))%"
            let at = number(cd, "sector") + 150
            rest.show([
                Facts("DMA", (h["dma"] as? [JSON] ?? []).map { ($0["name"] as? String ?? "", "\(hex8(u32($0["address"])))  \($0["busy"] as? Bool == true ? "busy" : $0["enabled"] as? Bool == true ? "ready" : "off")") }),
                Facts("Timers", (h["timers"] as? [JSON] ?? []).enumerated().map { i, t in ("Timer \(i)", "\(String(format: "%04X → %04X", u32(t["counter"]), u32(t["target"]))), \(t["source"] as? String ?? "")") }),
                Facts("CD-ROM", [("Drive", cd["state"] as? String ?? ""), ("At", String(format: "%02d:%02d:%02d", at / 4500, at / 75 % 60, at % 75)), ("Sectors read", "\(number(cd, "sectorsRead"))")]),
            ])
        }
        return ScrolledWindow(box.margin(14), horizontal: GTK_POLICY_NEVER)
    }

    /// Each with a light, for when it's waiting.
    private static func interrupts() -> Widget {
        let g = Grid(rowSpacing: 4, columnSpacing: 12)
        var lights: [(area: DrawingArea, name: Label)] = [], waiting: [Bool] = []
        g.track {
            _ = d.hardwareNumber
            let all = d.hardware["irq"] as? [JSON] ?? []
            if all.count != lights.count {
                g.removeAll()
                waiting = all.map { _ in false }
                lights = all.enumerated().map { i, x in
                    let a = DrawingArea(width: 9, height: 9) { c, w, h in
                        if waiting.indices.contains(i), waiting[i] { c.paint(Ink.orange) } else { c.color(0.5, 0.5, 0.5, 0.35) }
                        c.circle(w / 2, h / 2, radius: 3.5)
                        c.fill()
                    }.align(vertical: GTK_ALIGN_CENTER), l = Label(x["name"] as? String ?? "", style: "caption").xalign(0)
                    g.attach(Box(.horizontal, spacing: 5) { a; l }.expand(horizontal: true), column: Int32(i % 3), row: Int32(i / 3))
                    return (a, l)
                }
            }
            for (i, x) in all.enumerated() {
                lights[i].name.setStyle("dim-label", x["enabled"] as? Bool != true)
                let now = x["pending"] as? Bool == true
                if waiting[i] != now { waiting[i] = now; lights[i].area.queueDraw() }
            }
        }
        return g
    }

    /// The 24 voices, to look at and to silence.
    private static func voices() -> Widget {
        let g = Grid(rowSpacing: 4, columnSpacing: 4)
        gtk_grid_set_column_homogeneous(cast(g.widget), 1)
        var now: [(level: Double, muted: Bool)] = Array(repeating: (0, false), count: 24)
        let all = (0..<24).map { n in
            let area = DrawingArea(width: 20, height: 28) { c, w, h in
                c.color(0.5, 0.5, 0.5, 0.2); c.roundedRectangle(0, 0, w, h, radius: 3); c.fill()
                let up = h * now[n].level
                if up > 0 { if now[n].muted { c.color(0.5, 0.5, 0.5) } else { c.paint(Ink.green) }; c.roundedRectangle(0, h - up, w, up, radius: min(3, up / 2)); c.fill() }
            }
            let label = Label("\(n)", style: "voice-number")
            let b = Button(child: Box(.vertical, spacing: 2) { area; label }) {
                let bits = now.enumerated().reduce(UInt32(0)) { $0 | ($1.element.muted ? 1 << UInt32($1.offset) : 0) }
                d.run("options", ["mutedVoices": bits ^ 1 << UInt32(n)])
            }.style("flat", "voice")
            g.attach(b, column: Int32(n % 6), row: Int32(n / 6))
            return (area, label, b)
        }
        g.track {
            _ = d.hardwareNumber
            for (n, v) in ((d.hardware["spu"] as? JSON)?["voices"] as? [JSON] ?? []).prefix(24).enumerated() {
                let new = (min(1, max(0, Double(v["level"] as? Int ?? 0) / 32767)), v["muted"] as? Bool == true)
                all[n].1.setStyle("off", new.1)
                all[n].2.tooltip("\(v["phase"] as? String ?? ""), \(Int((v["hz"] as? NSNumber)?.doubleValue ?? 0)) Hz").accessibleLabel("Voice \(n)\(new.1 ? ", silenced" : "")")
                if new != now[n] { now[n] = new; all[n].0.queueDraw() }
            }
        }
        return Box(.vertical, spacing: 6) { Label("Click a voice to silence it.", style: "caption", "dim-label").xalign(0); g }
    }
}
