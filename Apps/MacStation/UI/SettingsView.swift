import GameController
import StationKit
import SwiftUI
import UniformTypeIdentifiers

struct SettingsView: View {
    var body: some View {
        TabView {
            Tab("General", systemImage: "gearshape") { GeneralSettings() }
            Tab("Picture & Sound", systemImage: "tv") { PictureSettings() }
            Tab("Controllers", systemImage: "gamecontroller") { ControllerSettings() }
            Tab("BIOS", systemImage: "memorychip") { BIOSView() }
        }
        .frame(width: 580)
    }
}

private struct GeneralSettings: View {
    @State private var s = AppSettings.shared
    @AppStorage(LaunchScreen.key, store: AppSettings.store) private var launch = LaunchScreen.preference
    var body: some View {
        Form {
            Picker("When MacStation opens, show", selection: $launch) { ForEach(LaunchScreen.allCases) { Text($0.title).tag($0) } }
            Section("Discs") {
                Toggle(isOn: $s.fastBoot) { Text("Skip the opening logos"); Text("Straight to the game when it’s switched on.") }.onChange(of: s.fastBoot) { Machine.shared.optionsChanged() }
                Picker(selection: $s.discSpeed) { Text("As it was").tag(1); ForEach([2, 4, 8, 16], id: \.self) { Text("\($0)× faster").tag($0) } } label: { Text("Disc speed"); Text("Shorter loading. A few games mind.") }
                    .onChange(of: s.discSpeed) { Machine.shared.optionsChanged() }
            }
            Section("Memory Cards") {
                Toggle(isOn: $s.cardPerGame) { Text("A card for each game"); Text("In slot 1. Otherwise they all share the one you’ve chosen.") }.onChange(of: s.cardPerGame) { Machine.shared.insertCards() }
            }
            Section("Running") {
                Toggle(isOn: $s.rewindEnabled) { Text("Rewind"); Text("Keeps the last minute, to go back to and for the debugger’s backwards steps.") }.onChange(of: s.rewindEnabled) { Machine.shared.optionsChanged() }
                Toggle("Pause when MacStation’s in the background", isOn: $s.pauseInBackground)
            }
            Section("AI Agents") {
                Toggle(isOn: $s.servesAgents) { Text("Let agents attach"); Text("Programs on this Mac, run by you, can work the console with MCP. Changes when MacStation next opens.") }
            }
        }.formStyle(.grouped).fixedSize(horizontal: false, vertical: true)
    }
}

private struct PictureSettings: View {
    @State private var s = AppSettings.shared
    var body: some View {
        Form {
            Section("Picture") {
                Picker("Style", selection: $s.displayStyle) { ForEach(DisplayStyle.allCases) { Text($0.name).tag($0) } }.pickerStyle(.segmented)
                Toggle(isOn: $s.widescreen) { Text("Stretch to 16:9"); Text("For games with a widescreen setting of their own.") }
            }
            Section("Sound") {
                Slider(value: $s.volume, in: 0...1) { Text("Volume") } minimumValueLabel: { Image(systemName: "speaker") } maximumValueLabel: { Image(systemName: "speaker.wave.3") }
                    .onChange(of: s.volume) { Machine.shared.applyVolume() }
                Toggle("Mute", isOn: $s.muted).onChange(of: s.muted) { Machine.shared.applyVolume() }
            }
        }.formStyle(.grouped).fixedSize(horizontal: false, vertical: true)
    }
}

private struct ControllerSettings: View {
    @State private var s = AppSettings.shared
    @State private var waiting: KeyAction?
    @State private var monitor: Any?
    @State private var connected: [String] = []
    private let columns = [GridItem(.flexible(), spacing: 20), GridItem(.flexible())]

    var body: some View {
        Form {
            Section {
                ForEach(0..<2) { i in
                    Picker("Port \(i + 1)", selection: $s.padKinds[i]) {
                        Text("Nothing").tag(PadKind.none)
                        Text("Controller (no sticks)").tag(PadKind.digital)
                        Text("DualShock").tag(PadKind.dualShock)
                    }.onChange(of: s.padKinds[i]) { InputCenter.shared.update() }
                }
                LabeledContent("Connected", value: connected.isEmpty ? "None: the keyboard is player 1" : connected.joined(separator: ", "))
            } header: { Text("Controllers") } footer: { Text("Any controller that works with your Mac works here: the first is player 1, the second player 2.").foregroundStyle(.secondary) }
            Section {
                LazyVGrid(columns: columns, spacing: 6) {
                    ForEach(KeyAction.allCases) { a in
                        HStack {
                            Text(a.name)
                            Spacer()
                            Button(waiting == a ? "Press a key…" : keys(a)) { wait(a) }.frame(minWidth: 90).foregroundStyle(waiting == a ? Color.accentColor : .primary)
                        }.font(.callout)
                    }
                }
            } header: { HStack { Text("Keyboard"); Spacer(); Button("Restore Defaults") { s.keyMap = KeyAction.standard } } } footer: { Text("Delete clears a key.").foregroundStyle(.secondary) }
        }
        .formStyle(.grouped).frame(height: 620)
        .onAppear { list() }
        .onReceive(NotificationCenter.default.publisher(for: .GCControllerDidConnect)) { _ in list() }
        .onReceive(NotificationCenter.default.publisher(for: .GCControllerDidDisconnect)) { _ in list() }
        .onDisappear { stop() }
    }
    private func list() { connected = GCController.controllers().map { $0.vendorName ?? "Controller" } }
    private func keys(_ a: KeyAction) -> String {
        let k = s.keyMap.filter { $0.value == a }.keys.sorted().map(KeyAction.keyName)
        return k.isEmpty ? "—" : k.joined(separator: ", ")
    }
    private func wait(_ a: KeyAction) {
        stop()
        waiting = a
        monitor = NSEvent.addLocalMonitorForEvents(matching: [.keyDown, .flagsChanged]) { e in
            if e.type == .flagsChanged, e.modifierFlags.isDisjoint(with: [.shift, .control, .option]) { return e }
            var m = s.keyMap.filter { $0.value != a }
            if e.keyCode != 51 { m[e.keyCode] = a }
            if e.keyCode != 53 { s.keyMap = m }
            stop()
            return nil
        }
    }
    private func stop() { if let monitor { NSEvent.removeMonitor(monitor) }; monitor = nil; waiting = nil }
}

/// Which BIOS the console has.
struct BIOSView: View {
    @State private var s = AppSettings.shared
    @State private var list: [AppSettings.BIOS] = []
    @State private var error: String?
    var body: some View {
        Form {
            Section {
                Picker("BIOS", selection: Binding(get: { s.bios }, set: { s.bios = $0; Machine.shared.biosChanged() })) {
                    VStack(alignment: .leading) { Text("OpenBIOS"); Text("Free, and part of MacStation").font(.caption).foregroundStyle(.secondary) }.tag("")
                    ForEach(list) { b in VStack(alignment: .leading) { Text(b.name); Text(b.file).font(.caption).foregroundStyle(.secondary) }.tag(b.file) }
                }.pickerStyle(.radioGroup).labelsHidden()
                Button("Add a BIOS…") { choose() }
                if let error { Text(error).foregroundStyle(.red) }
            } header: { Text("The Console’s BIOS") } footer: {
                Text("OpenBIOS is free and runs many games, but some need Sony’s own, which MacStation can’t include: if you have a console, you can copy its BIOS to a file and add it here. Changing it restarts the console.").foregroundStyle(.secondary)
            }
        }
        .formStyle(.grouped).frame(width: 540).fixedSize(horizontal: false, vertical: true)
        .onAppear { list = s.bioses }
        .dropDestination(for: URL.self) { u, _ in u.first.map(add); return true }
    }
    private func choose() {
        let p = NSOpenPanel()
        p.message = "Choose a PlayStation BIOS: a 512K file"
        if p.runModal() == .OK, let u = p.url { add(u) }
    }
    private func add(_ u: URL) {
        do { try s.addBIOS(u); list = s.bioses; error = nil; Machine.shared.biosChanged() } catch { self.error = error.localizedDescription }
    }
}
