import StationKit
import SwiftUI

struct DebuggerWindow: View {
    @State private var machine = Machine.shared
    @State private var tab = Lower.memory
    enum Lower: String, CaseIterable, Identifiable { case memory = "Memory", log = "Log", console = "Console", trace = "Trace", profile = "Profile"; var id: Self { self } }
    private var d: DebuggerModel { machine.debugger }

    var body: some View {
        HSplitView {
            VSplitView {
                DisassemblyView(d: d).frame(minHeight: 200, maxHeight: .infinity)
                VStack(spacing: 0) {
                    Picker("Show", selection: $tab) { ForEach(Lower.allCases) { Text($0.rawValue).tag($0) } }.pickerStyle(.segmented).labelsHidden().padding(8)
                    switch tab {
                    case .memory: MemoryView(d: d)
                    case .log: LogView(d: d)
                    case .console: ConsoleTextView(d: d)
                    case .trace: TraceView(d: d)
                    case .profile: ProfileView(d: d)
                    }
                }
                .frame(minHeight: 160, idealHeight: 260, maxHeight: .infinity)
            }
            .frame(minWidth: 520, maxWidth: .infinity)
            SidePanel(d: d).frame(minWidth: 300, idealWidth: 330, maxWidth: 460)
        }
        .frame(minWidth: 860, minHeight: 560)
        .navigationTitle("Debugger")
        .navigationSubtitle(machine.isOn ? machine.stopReason ?? (machine.paused ? "Paused" : "Running") : "The console’s off")
        .toolbar { toolbar }
        .alert("Debugger", isPresented: Binding(get: { d.error != nil }, set: { if !$0 { d.error = nil } })) { Button("OK") {} } message: { Text(d.error ?? "") }
        .onAppear { d.watchers += 1; d.refresh(follow: true) }
        .onDisappear { d.watchers -= 1 }
        .onChange(of: machine.isOn) { d.refresh(follow: true) }
        .disabled(!machine.isOn)
    }

    // (The Debug menu has these keys too, but it can still think there's nothing on, and then they'd do nothing.)
    private static func f(_ n: Int) -> KeyEquivalent { KeyEquivalent(Character(UnicodeScalar(NSF1FunctionKey + n - 1)!)) }
    @ToolbarContentBuilder private var toolbar: some ToolbarContent {
        ToolbarItemGroup {
            Button { d.shiftF5() } label: { Label("Reverse", systemImage: "backward.end.fill") }.keyboardShortcut(Self.f(5), modifiers: .shift).help("Run backwards to the last breakpoint (⇧F5)")
            Button { d.f7(back: true) } label: { Label("Step Back", systemImage: "arrow.uturn.backward") }.keyboardShortcut(Self.f(7), modifiers: .shift).help("Back one instruction (⇧F7)")
        }
        ToolbarItem {
            Button { machine.togglePause() } label: { Label(machine.paused ? "Continue" : "Pause", systemImage: machine.paused ? "play.fill" : "pause.fill") }
                .help(machine.paused ? "Continue" : "Pause")
        }
        ToolbarItemGroup {
            Button { d.step("over") } label: { Label("Step Over", systemImage: "arrow.turn.up.right") }.keyboardShortcut(Self.f(6), modifiers: []).help("Step over calls (F6)")
            Button { d.f7(back: false) } label: { Label("Step Into", systemImage: "arrow.down.to.line") }.keyboardShortcut(Self.f(7), modifiers: []).help("One instruction (F7)")
            Button { d.step("out") } label: { Label("Step Out", systemImage: "arrow.up.to.line") }.keyboardShortcut(Self.f(8), modifiers: []).help("Run until this function returns (F8)")
            Button { d.step("frame") } label: { Label("Next Frame", systemImage: "forward.frame") }.keyboardShortcut(Self.f(9), modifiers: []).help("Run to the next frame (F9)")
            Menu {
                Button("Next Source Line") { d.step("line_over") }
                Button("Into Source Line") { d.step("line") }
                Divider()
                Button("Next Scanline") { d.step("scanline") }
                Button("Next Interrupt") { d.step("interrupt") }
            } label: { Label("More Steps", systemImage: "ellipsis") }.help("Other ways to step")
        }
        ToolbarItem { Button { d.show(d.pc) } label: { Label("Show PC", systemImage: "scope") }.help("Show where it is") }
        ToolbarItem {
            Menu {
                Button("Load Symbols…") { d.loadSymbols() }
                Button("Forget Symbols") { d.run("clear_symbols") }.disabled(d.symbolCount == 0)
                Text(d.symbolCount == 0 ? "None loaded" : "\(d.symbolCount) loaded")
            } label: { Label("Symbols", systemImage: "tag") }
        }
        ToolbarItem { Button { Windows.open(.vram) } label: { Label("Video Memory", systemImage: "square.grid.3x3.square") }.help("Look at video memory") }
    }
}

/// Scroll wheels, where a view only draws what's in sight.
struct ScrollCatcher: NSViewRepresentable {
    let rowHeight: CGFloat
    let action: (Int) -> Void
    final class Catcher: NSView {
        var action: ((Int) -> Void)?
        var rowHeight: CGFloat = 18
        private var monitor: Any?
        private var left: CGFloat = 0
        override func hitTest(_ point: NSPoint) -> NSView? { nil }
        override func viewDidMoveToWindow() {
            if let monitor { NSEvent.removeMonitor(monitor); self.monitor = nil }
            guard window != nil else { return }
            monitor = NSEvent.addLocalMonitorForEvents(matching: .scrollWheel) { [weak self] e in
                guard let self, e.window === window, bounds.contains(convert(e.locationInWindow, from: nil)) else { return e }
                left -= e.hasPreciseScrollingDeltas ? e.scrollingDeltaY / rowHeight : e.scrollingDeltaY * 3
                let n = Int(left.rounded(.towardZero))
                if n != 0 { left -= CGFloat(n); action?(n) }
                return nil
            }
        }
    }
    func makeNSView(context: Context) -> Catcher { Catcher() }
    func updateNSView(_ v: Catcher, context: Context) { v.action = action; v.rowHeight = rowHeight }
}

/// "Go to": an address, symbol or expression.
private struct GoField: View {
    let d: DebuggerModel, prompt: String, go: (UInt32) -> Void
    @State private var text = ""
    var body: some View {
        TextField("Go to", text: $text, prompt: Text(prompt)).textFieldStyle(.roundedBorder).font(.system(.body, design: .monospaced)).labelsHidden()
            .onSubmit { if !text.isEmpty { d.go(text, then: go) } }
    }
}

// MARK: - Disassembly

private struct DisassemblyView: View {
    let d: DebuggerModel
    @State private var selected: UInt32?
    @State private var patching: DebuggerModel.Line?
    @State private var patch = ""
    @FocusState private var focused: Bool
    private let row = 19.0

    var body: some View {
        VStack(spacing: 0) {
            HStack { GoField(d: d, prompt: "Go to an address, symbol or expression: main, ra, 0x80010000") { d.top = $0 & ~3; selected = $0 & ~3 } }.padding(8)
            Divider()
            GeometryReader { g in
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(d.lines) { l in
                        if let f = l.file, let n = l.line {
                            HStack(spacing: 6) {
                                Text("\((f as NSString).lastPathComponent):\(n)").foregroundStyle(.tertiary)
                                Text(d.source(f, n) ?? "").foregroundStyle(.green)
                            }
                            .font(.system(size: 11, design: .monospaced)).lineLimit(1).padding(.leading, 34).frame(height: row)
                        }
                        if let s = l.symbol { Text(s + ":").font(.system(size: 12, weight: .bold, design: .monospaced)).foregroundStyle(.purple).padding(.leading, 34).frame(height: row).lineLimit(1) }
                        line(l)
                    }
                }
                .frame(width: g.size.width, height: g.size.height, alignment: .topLeading)
                .clipped()
                .background(ScrollCatcher(rowHeight: row) { d.top = d.top &+ UInt32(bitPattern: Int32($0 * 4)) })
                .onChange(of: g.size.height, initial: true) { d.rows = max(4, Int(g.size.height / row)) }
            }
            .focusable().focusEffectDisabled().focused($focused)
            .onAppear { focused = true }
            .onMoveCommand { m in
                if m == .up || m == .down {
                    let a = (selected ?? d.pc) &+ (m == .up ? UInt32(bitPattern: -4) : 4)
                    selected = a
                    d.show(a)
                }
            }
        }
        .background(Color(nsColor: .textBackgroundColor))
        .alert("Change the instruction at \(hex8(patching?.address ?? 0))", isPresented: Binding(get: { patching != nil }, set: { if !$0 { patching = nil } })) {
            TextField("Assembly", text: $patch)
            Button("Change") { if let p = patching { d.patch(p.address, patch) } }
            Button("Cancel", role: .cancel) {}
        } message: { Text("It’s changed in memory only. Separate several with semicolons.") }
    }

    private func line(_ l: DebuggerModel.Line) -> some View {
        HStack(spacing: 10) {
            Button { d.toggleBreakpoint(l) } label: {
                ZStack {
                    // How much time was spent here, when profiling.
                    Rectangle().fill(l.cycles > 0 ? Color.orange.opacity(0.12 + 0.55 * log(Double(l.cycles + 1)) / log(Double(d.hottest + 2))) : Color.primary.opacity(0.04))
                    if l.breakpoint != nil { Circle().fill(l.breakpointEnabled ? Color.red : Color.red.opacity(0.35)).padding(4) }
                    if l.current { Image(systemName: "arrowtriangle.right.fill").font(.system(size: 10)).foregroundStyle(l.breakpoint == nil ? Color.accentColor : .white) }
                }
                .frame(width: 24, height: row).contentShape(Rectangle())
            }
            .buttonStyle(.plain)
            .accessibilityLabel(l.breakpoint == nil ? "Add breakpoint" : "Remove breakpoint")
            Text(hex8(l.address)).foregroundStyle(.secondary)
            Text(hex8(l.op)).foregroundStyle(.tertiary)
            Text(l.text).fontWeight(l.current ? .bold : .regular).foregroundStyle(colour(l.text))
            if let n = l.note { Text("; \(n)").foregroundStyle(.teal) }
            if l.current, d.inDelaySlot { Text("; delay slot").foregroundStyle(.orange) }
            Spacer(minLength: 0)
        }
        .font(.system(size: 12, design: .monospaced)).lineLimit(1)
        .frame(height: row)
        .background(l.current ? Color.accentColor.opacity(0.2) : selected == l.address ? Color.primary.opacity(0.1) : .clear)
        .contentShape(Rectangle())
        .onTapGesture(count: 2) { patch = l.text; patching = l }
        .simultaneousGesture(TapGesture().onEnded { selected = l.address; focused = true })
        .contextMenu {
            Button("Run to Here") { d.step("to", ["address": l.address]) }
            Button(l.breakpoint == nil ? "Add Breakpoint" : "Remove Breakpoint") { d.toggleBreakpoint(l) }
            Button("Continue from Here") { d.setRegister("pc", "\(l.address)") }
            Divider()
            if let t = l.target { Button("Go to \(hex8(t))") { d.top = t; selected = t } }
            Button("Show in Memory") { d.memoryTop = l.address & ~15 }
            Button("Change Instruction…") { patch = l.text; patching = l }
            Button("Replace with nop") { d.patch(l.address, "nop") }
            Divider()
            Button("Copy") { NSPasteboard.general.clearContents(); NSPasteboard.general.setString("\(hex8(l.address))  \(hex8(l.op))  \(l.text)", forType: .string) }
        }
    }

    private func colour(_ s: String) -> Color {
        if s.hasPrefix("nop") { return .secondary }
        if s.hasPrefix("j") || s.hasPrefix("b") { return .blue }
        if s.hasPrefix("syscall") || s.hasPrefix("rfe") { return .red }
        return .primary
    }
}

// MARK: - Memory

private struct MemoryView: View {
    let d: DebuggerModel
    @State private var selected: Int?
    @State private var typed = ""
    @FocusState private var focused: Bool
    private let row = 18.0, cell = 22.0

    var body: some View {
        VStack(spacing: 0) {
            HStack {
                GoField(d: d, prompt: "Go to an address or expression") { d.memoryTop = $0 & ~15; selected = Int($0 & 15) }
                Menu("Jump") {
                    ForEach([("Main memory", UInt32(0x8000_0000)), ("Programs start here", 0x8001_0000), ("Scratchpad", 0x1F80_0000), ("BIOS", 0xBFC0_0000)], id: \.1) { n, a in Button(n) { d.memoryTop = a } }
                    Button("Stack") { d.go("sp") { d.memoryTop = $0 & ~15 } }
                }.fixedSize()
                if let i = selected {
                    Button("Watch") { d.run("add_breakpoint", ["kind": "write", "address": d.memoryTop &+ UInt32(i), "length": 1]) }.help("Stop when this byte’s written")
                }
            }
            .padding(.horizontal, 8).padding(.bottom, 8)
            GeometryReader { g in
                VStack(alignment: .leading, spacing: 0) {
                    ForEach(0..<d.memory.count / 16, id: \.self) { r in
                        HStack(spacing: 0) {
                            Text(hex8(d.memoryTop &+ UInt32(r * 16))).foregroundStyle(.secondary).frame(width: 78, alignment: .leading)
                            ForEach(0..<16, id: \.self) { c in
                                let i = r * 16 + c, b = d.memory[i]
                                Text(selected == i && !typed.isEmpty ? typed + "_" : String(format: "%02X", b))
                                    .foregroundStyle(d.memoryChanged.contains(i) ? Color.red : b == 0 ? Color.secondary.opacity(0.6) : .primary)
                                    .frame(width: cell, height: row)
                                    .background(selected == i ? Color.accentColor.opacity(0.35) : .clear)
                                    .contentShape(Rectangle())
                                    .onTapGesture { selected = i; typed = ""; focused = true }
                                    .padding(.trailing, c % 4 == 3 ? 6 : 0)
                            }
                            Text(String(d.memory[(r * 16)..<(r * 16 + 16)].map { (32..<127).contains($0) ? Character(UnicodeScalar($0)) : "·" })).foregroundStyle(.secondary).padding(.leading, 6)
                        }
                        .frame(height: row)
                    }
                }
                .font(.system(size: 12, design: .monospaced))
                .padding(.leading, 10)
                .frame(width: g.size.width, height: g.size.height, alignment: .topLeading)
                .clipped()
                .background(ScrollCatcher(rowHeight: row) { d.memoryTop = d.memoryTop &+ UInt32(bitPattern: Int32($0 * 16)); selected = nil })
                .onChange(of: g.size.height, initial: true) { d.memoryRows = max(1, Int(g.size.height / row)) }
            }
            .focusable().focusEffectDisabled().focused($focused)
            .onKeyPress(characters: .init(charactersIn: "0123456789abcdefABCDEF")) { k in
                guard let i = selected else { return .ignored }
                typed += k.characters.uppercased()
                if typed.count == 2, let v = UInt8(typed, radix: 16) {
                    d.write(d.memoryTop &+ UInt32(i), v)
                    typed = ""
                    if i + 1 < d.memory.count { selected = i + 1 }
                }
                return .handled
            }
            .onMoveCommand { m in
                guard let i = selected else { return }
                typed = ""
                let to = i + (m == .left ? -1 : m == .right ? 1 : m == .up ? -16 : 16)
                if d.memory.indices.contains(to) { selected = to } else { d.memoryTop = d.memoryTop &+ UInt32(bitPattern: to < 0 ? -16 : 16) }
            }
        }
        .background(Color(nsColor: .textBackgroundColor))
    }
}

// MARK: - Logs, trace and profile

private struct LogView: View {
    let d: DebuggerModel
    var body: some View {
        List(d.log) { l in
            HStack(alignment: .firstTextBaseline) {
                Text(l.seconds.formatted(.number.precision(.fractionLength(4)))).foregroundStyle(.secondary).frame(width: 90, alignment: .trailing)
                Text(l.text).textSelection(.enabled)
            }.font(.system(size: 12, design: .monospaced))
        }
        .defaultScrollAnchor(.bottom)
        .overlay { if d.log.isEmpty { ContentUnavailableView("Nothing logged", systemImage: "text.alignleft", description: Text("Give a breakpoint a message, and it’s written here instead of stopping.")) } }
        .overlay(alignment: .bottomTrailing) { if !d.log.isEmpty { Button("Clear") { d.clearLogs() }.padding(10) } }
    }
}

private struct ConsoleTextView: View {
    let d: DebuggerModel
    var body: some View {
        ScrollView {
            Text(d.tty).font(.system(size: 12, design: .monospaced)).textSelection(.enabled).frame(maxWidth: .infinity, alignment: .leading).padding(8)
        }
        .defaultScrollAnchor(.bottom)
        .background(Color(nsColor: .textBackgroundColor))
        .overlay { if d.tty.isEmpty { ContentUnavailableView("Nothing printed", systemImage: "terminal", description: Text("What programs print with printf, which a real console kept to itself.")) } }
    }
}

private struct TraceView: View {
    let d: DebuggerModel
    var body: some View {
        VStack(spacing: 0) {
            Toggle("Record every instruction", isOn: Binding(get: { d.tracing }, set: { d.run("trace", ["on": $0]) })).padding(.bottom, 6)
            List(d.trace) { t in
                HStack {
                    Text(hex8(t.address)).foregroundStyle(.secondary)
                    Text(t.text).frame(width: 230, alignment: .leading)
                    Text(t.effect).foregroundStyle(.teal).frame(width: 130, alignment: .leading)
                    Text(t.place).foregroundStyle(.secondary)
                }.font(.system(size: 12, design: .monospaced)).lineLimit(1)
                    .onTapGesture(count: 2) { d.show(t.address) }
            }.defaultScrollAnchor(.bottom)
        }
        .onAppear { d.wantsTrace = true; d.refresh() }
        .onDisappear { d.wantsTrace = false }
    }
}

private struct ProfileView: View {
    let d: DebuggerModel
    var body: some View {
        VStack(spacing: 0) {
            HStack {
                Toggle("Count where the time goes", isOn: Binding(get: { d.profiling }, set: { d.run("profile", ["on": $0]) }))
                Button("Start Again") { d.run("profile", ["clear": true]) }
            }.padding(.bottom, 6)
            List(d.profile) { p in
                HStack {
                    Text("\(p.percent.formatted(.number.precision(.fractionLength(1))))%").monospacedDigit().frame(width: 54, alignment: .trailing)
                    GeometryReader { g in RoundedRectangle(cornerRadius: 2).fill(.orange.gradient).frame(width: max(1, g.size.width * p.percent / 100)) }.frame(width: 150, height: 9)
                    Text(p.name).font(.system(size: 12, design: .monospaced)).lineLimit(1)
                }.onTapGesture(count: 2) { d.show(p.address) }
            }
        }
        .onAppear { d.wantsProfile = true; d.refresh() }
        .onDisappear { d.wantsProfile = false }
    }
}

// MARK: - The side

private struct SidePanel: View {
    enum Tab: String, CaseIterable, Identifiable { case registers = "CPU", gte = "GTE", breakpoints = "Breaks", stack = "Stack", hardware = "Hardware"; var id: Self { self } }
    let d: DebuggerModel
    @State private var tab = Tab.registers
    var body: some View {
        VStack(spacing: 0) {
            Picker("Show", selection: $tab) { ForEach(Tab.allCases) { Text($0.rawValue).tag($0) } }.pickerStyle(.segmented).labelsHidden().padding(8)
            Divider()
            switch tab {
            case .registers: RegistersView(d: d)
            case .gte: GTEView(d: d)
            case .breakpoints: BreakpointsView(d: d)
            case .stack: StackView(d: d)
            case .hardware: HardwareView(d: d)
            }
        }
    }
}

private struct RegisterGrid: View {
    let d: DebuggerModel, title: String, registers: [DebuggerModel.Register]
    var editable = true
    @State private var editing: String?
    @State private var text = ""
    var body: some View {
        VStack(alignment: .leading, spacing: 4) {
            Text(title).font(.headline)
            LazyVGrid(columns: [GridItem(.flexible(), alignment: .leading), GridItem(.flexible(), alignment: .leading)], spacing: 2) {
                ForEach(registers) { r in
                    HStack(spacing: 6) {
                        Text(r.name).foregroundStyle(.secondary).frame(width: 46, alignment: .leading).minimumScaleFactor(0.6)
                        Text(hex8(r.value)).foregroundStyle(r.changed ? Color.red : .primary)
                    }
                    .font(.system(size: 12, design: .monospaced)).lineLimit(1)
                    .help("\(Int32(bitPattern: r.value))")
                    .onTapGesture(count: 2) { if editable { text = "0x" + hex8(r.value); editing = r.name } }
                    .contextMenu {
                        Button("Show in Memory") { d.memoryTop = r.value & ~15 }
                        Button("Show in Disassembly") { d.show(r.value) }
                        if editable { Button("Change…") { text = "0x" + hex8(r.value); editing = r.name } }
                    }
                }
            }
        }
        .alert("Change \(editing ?? "")", isPresented: Binding(get: { editing != nil }, set: { if !$0 { editing = nil } })) {
            TextField("Value", text: $text)
            Button("Change") { if let e = editing { d.setRegister(e, text) } }
            Button("Cancel", role: .cancel) {}
        }
    }
}

private struct RegistersView: View {
    let d: DebuggerModel
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                RegisterGrid(d: d, title: "Now", registers: d.special)
                RegisterGrid(d: d, title: "Registers", registers: d.general)
                RegisterGrid(d: d, title: "System", registers: d.cop0, editable: false)
                LabeledContent("Last cause", value: d.cause)
            }.padding(12)
        }
    }
}

private struct GTEView: View {
    let d: DebuggerModel
    var body: some View {
        ScrollView {
            VStack(alignment: .leading, spacing: 14) {
                RegisterGrid(d: d, title: "Data", registers: d.gteData)
                RegisterGrid(d: d, title: "Control", registers: d.gteControl)
            }.padding(12)
        }
        .onAppear { d.wantsGTE = true; d.refresh() }
        .onDisappear { d.wantsGTE = false }
    }
}

private struct StackView: View {
    let d: DebuggerModel
    var body: some View {
        List(d.stack) { f in
            VStack(alignment: .leading, spacing: 2) {
                Text(f.name).font(.system(size: 12, weight: f.id == 0 ? .bold : .regular, design: .monospaced))
                Text([hex8(f.pc), f.file.map { "\(($0 as NSString).lastPathComponent):\(f.line ?? 0)" } ?? ""].filter { !$0.isEmpty }.joined(separator: "  ")).font(.system(size: 10, design: .monospaced)).foregroundStyle(.secondary)
            }
            .contentShape(Rectangle())
            .onTapGesture { d.show(f.pc) }
        }
    }
}

private struct BreakpointsView: View {
    let d: DebuggerModel
    @State private var editing: DebuggerModel.Breakpoint?
    @State private var adding = false
    var body: some View {
        VStack(spacing: 0) {
            List(d.breakpoints) { b in
                HStack(alignment: .top) {
                    Toggle("On", isOn: Binding(get: { b.enabled }, set: { d.run("update_breakpoint", ["id": b.id, "enabled": $0]) })).labelsHidden()
                    VStack(alignment: .leading, spacing: 2) {
                        Text(b.place).font(.system(size: 12, weight: .medium, design: .monospaced)).lineLimit(2)
                        Text(details(b)).font(.caption).foregroundStyle(.secondary)
                    }
                    Spacer(minLength: 0)
                    Text("\(b.hits)").font(.caption.monospacedDigit()).padding(.horizontal, 6).background(.quaternary, in: Capsule()).help("Times it’s been met")
                }
                .contentShape(Rectangle())
                .onTapGesture(count: 2) { editing = b }
                .contextMenu {
                    Button("Edit…") { editing = b }
                    if b.kind == "execute" { Button("Show") { d.show(b.address) } }
                    Button("Delete", role: .destructive) { d.run("delete_breakpoint", ["id": b.id]) }
                }
            }
            .overlay { if d.breakpoints.isEmpty { ContentUnavailableView("No breakpoints", systemImage: "circle.fill", description: Text("Click beside an instruction, or add one for memory, an exception, an interrupt or a BIOS call.")) } }
            Divider()
            HStack {
                Button("Add…") { adding = true }
                Spacer()
                Button("Delete All") { d.run("delete_breakpoint", ["all": true]) }.disabled(d.breakpoints.isEmpty)
            }.padding(8)
        }
        .sheet(isPresented: $adding) { BreakpointSheet(d: d) }
        .sheet(item: $editing) { BreakpointSheet(d: d, editing: $0) }
    }
    private func details(_ b: DebuggerModel.Breakpoint) -> String {
        var s = [["execute": "When run", "read": "When read", "write": "When written", "access": "When used", "exception": "Exception", "interrupt": "Interrupt", "bios": "BIOS call"][b.kind] ?? b.kind]
        if !b.condition.isEmpty { s.append("if \(b.condition)") }
        if !b.log.isEmpty { s.append("logs “\(b.log)”") }
        if b.ignore > 0 { s.append("skips \(b.ignore)") }
        return s.joined(separator: " · ")
    }
}

private struct BreakpointSheet: View {
    let d: DebuggerModel
    var editing: DebuggerModel.Breakpoint?
    @Environment(\.dismiss) private var dismiss
    @State private var kind = "execute"
    @State private var address = ""
    @State private var length = "4"
    @State private var condition = ""
    @State private var log = ""
    @State private var ignore = 0
    @State private var source = "vblank"

    var body: some View {
        VStack(alignment: .leading) {
            Form {
                if editing == nil {
                    Picker("Stop when", selection: $kind) {
                        Text("An instruction runs").tag("execute")
                        Text("Memory’s written").tag("write")
                        Text("Memory’s read").tag("read")
                        Text("Memory’s read or written").tag("access")
                        Text("The CPU takes an exception").tag("exception")
                        Text("There’s an interrupt").tag("interrupt")
                        Text("The BIOS is called").tag("bios")
                    }
                    if ["execute", "read", "write", "access"].contains(kind) { TextField("Address", text: $address, prompt: Text("An address, symbol or expression")) }
                    if ["read", "write", "access"].contains(kind) { TextField("Bytes", text: $length) }
                    if kind == "interrupt" { TextField("Which", text: $source, prompt: Text("vblank, gpu, cdrom, dma, timer0…")) }
                }
                TextField("Only if", text: $condition, prompt: Text("a0 == 3 && [0x80010000] > 5"))
                TextField("Log instead of stopping", text: $log, prompt: Text("score is {[score]}"))
                Stepper("Skip the first \(ignore)", value: $ignore, in: 0...100_000)
            }
            HStack {
                Spacer()
                Button("Cancel") { dismiss() }.keyboardShortcut(.cancelAction)
                Button(editing == nil ? "Add" : "Change") { done() }.keyboardShortcut(.defaultAction)
                    .disabled(editing == nil && ["execute", "read", "write", "access"].contains(kind) && address.isEmpty)
            }
        }
        .formStyle(.grouped).frame(width: 440).padding(.bottom, 14).padding(.trailing, 14)
        .onAppear { if let e = editing { (condition, log, ignore) = (e.condition, e.log, e.ignore) } }
    }
    private func done() {
        var a: JSON = ["condition": condition, "log": log, "ignore": ignore]
        if let e = editing { a["id"] = e.id; d.run("update_breakpoint", a) } else {
            a["kind"] = kind
            if !address.isEmpty { a["address"] = address }
            if ["read", "write", "access"].contains(kind) { a["length"] = Int(length) ?? 4 }
            if kind == "interrupt", !source.isEmpty { a["source"] = source }
            d.run("add_breakpoint", a)
        }
        dismiss()
    }
}

private struct HardwareView: View {
    let d: DebuggerModel

    var body: some View {
        let _ = d.hardwareNumber
        let h = d.hardware, g = h["gpu"] as? JSON ?? [:], cd = h["cdrom"] as? JSON ?? [:], last = g["lastFrame"] as? JSON ?? [:]
        ScrollView {
            VStack(alignment: .leading, spacing: 16) {
                group("Interrupts") {
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible(), alignment: .leading), count: 3), spacing: 4) {
                        ForEach(Array((h["irq"] as? [JSON] ?? []).enumerated()), id: \.offset) { _, i in
                            HStack(spacing: 5) {
                                Circle().fill(i["pending"] as? Bool == true ? Color.orange : .secondary.opacity(0.25)).frame(width: 7, height: 7)
                                Text(i["name"] as? String ?? "").foregroundStyle(i["enabled"] as? Bool == true ? .primary : .tertiary)
                            }.font(.caption)
                        }
                    }
                }
                group("Graphics") {
                    row("Picture", "\(g["width"] ?? 0) × \(g["height"] ?? 0)\(g["interlaced"] as? Bool == true ? " interlaced" : ""), \(g["pal"] as? Bool == true ? "PAL" : "NTSC")")
                    row("Scanline", "\(g["scanline"] ?? 0) of \(g["lines"] ?? 0)")
                    row("Drawing in", rect(g["drawArea"]))
                    row("Texture page", "\(rect(g["texturePage"])), \(g["textureDepth"] ?? 0)-bit")
                    row("Last frame", "\(last["polygons"] ?? 0) polygons, \(last["rectangles"] ?? 0) sprites, \(last["lines"] ?? 0) lines")
                    let busy = Double(last["busyCycles"] as? Int ?? 0) / (Station.hz * 11 / 7 / max(1, g["refresh"] as? Double ?? 60))
                    HStack { Text("Drawing time").foregroundStyle(.secondary); ProgressView(value: min(1, busy)); Text("\(Int(busy * 100))%").monospacedDigit() }.font(.callout)
                }
                group("DMA") {
                    ForEach(Array((h["dma"] as? [JSON] ?? []).enumerated()), id: \.offset) { _, c in
                        row(c["name"] as? String ?? "", "\(hex8(u32(c["address"])))  \(c["busy"] as? Bool == true ? "busy" : c["enabled"] as? Bool == true ? "ready" : "off")")
                    }
                }
                group("Timers") {
                    ForEach(Array((h["timers"] as? [JSON] ?? []).enumerated()), id: \.offset) { i, t in
                        row("Timer \(i)", "\(String(format: "%04X", u32(t["counter"]))) → \(String(format: "%04X", u32(t["target"]))), \(t["source"] as? String ?? "")")
                    }
                }
                group("CD-ROM") {
                    row("Drive", cd["state"] as? String ?? "")
                    let s = (cd["sector"] as? Int ?? 0) + 150
                    row("At", String(format: "%02d:%02d:%02d", s / 4500, s / 75 % 60, s % 75))
                    row("Sectors read", "\(cd["sectorsRead"] ?? 0)")
                }
                group("Voices") {
                    Text("Click a voice to silence it.").font(.caption).foregroundStyle(.secondary)
                    LazyVGrid(columns: Array(repeating: GridItem(.flexible()), count: 6), spacing: 6) {
                        ForEach(Array(((h["spu"] as? JSON)?["voices"] as? [JSON] ?? []).enumerated()), id: \.offset) { i, v in
                            let level = Double(v["level"] as? Int ?? 0) / 32767, off = v["muted"] as? Bool == true
                            Button {
                                var m: UInt32 = 0
                                for (n, x) in ((h["spu"] as? JSON)?["voices"] as? [JSON] ?? []).enumerated() where x["muted"] as? Bool == true { m |= 1 << UInt32(n) }
                                d.run("options", ["mutedVoices": m ^ 1 << UInt32(i)])
                            } label: {
                                VStack(spacing: 2) {
                                    ZStack(alignment: .bottom) {
                                        RoundedRectangle(cornerRadius: 3).fill(.quaternary)
                                        RoundedRectangle(cornerRadius: 3).fill(off ? Color.gray : .green).frame(height: 28 * level)
                                    }.frame(height: 28)
                                    Text("\(i)").font(.system(size: 9)).strikethrough(off).foregroundStyle(off ? .red : .secondary)
                                }
                            }
                            .buttonStyle(.plain)
                            .help("\(v["phase"] as? String ?? ""), \(Int(v["hz"] as? Double ?? 0)) Hz")
                        }
                    }
                }
            }.padding(12)
        }
        .onAppear { d.wantsHardware = true; d.refresh() }
        .onDisappear { d.wantsHardware = false }
    }
    private func rect(_ v: Any?) -> String { (v as? [Int] ?? []).map(String.init).joined(separator: ", ") }
    private func row(_ k: String, _ v: String) -> some View { HStack { Text(k).foregroundStyle(.secondary); Spacer(); Text(v).monospacedDigit().lineLimit(1) }.font(.callout) }
    private func group<C: View>(_ t: String, @ViewBuilder _ c: () -> C) -> some View { VStack(alignment: .leading, spacing: 5) { Text(t).font(.headline); c() } }
}
