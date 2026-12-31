import StationKit
import SwiftUI

/// The memory cards: which is in each slot, and what's on it.
struct CardsWindow: View {
    @State private var machine = Machine.shared
    @State private var version = 0
    var body: some View {
        HStack(alignment: .top, spacing: 0) {
            SlotView(slot: 0, version: $version)
            Divider()
            SlotView(slot: 1, version: $version)
        }
        .frame(minWidth: 680, minHeight: 440)
        .navigationTitle("Memory Cards")
        .toolbar {
            Button { NSWorkspace.shared.open(Machine.cardFolder) } label: { Label("Show in Finder", systemImage: "folder") }.help("Show the cards’ files in the Finder")
        }
    }
}

private struct SlotView: View {
    struct Save: Identifiable { var id: Int, title: String, serial: String, blocks: Int, icon: CGImage? }
    let slot: Int
    @Binding var version: Int
    @State private var machine = Machine.shared
    @State private var saves: [Save] = []
    @State private var free = 0
    @State private var formatted = true
    @State private var deleting: Save?
    @State private var naming = false
    @State private var name = ""
    @State private var error: String?

    private var card: String { let _ = version; return machine.cardName(slot) }
    private var url: URL { Machine.cardFolder.appendingPathComponent(card) }

    var body: some View {
        VStack(alignment: .leading, spacing: 12) {
            HStack {
                Text("Slot \(slot + 1)").font(.title2.bold())
                Light(label: "BUSY", on: machine.cardBusy[slot], colour: .orange)
                Spacer()
                if slot == 0, AppSettings.shared.cardPerGame, machine.disc != nil {
                    Text(card).foregroundStyle(.secondary).help("Each game has its own card: change that in Settings")
                } else {
                    Picker("Card", selection: Binding(get: { card }, set: { machine.chooseCard(slot, $0); version += 1 })) {
                        Text("No Card").tag(Machine.noCard)
                        ForEach(Array(Set(machine.cards + (card == Machine.noCard ? [] : [card]))).sorted(), id: \.self) { Text(($0 as NSString).deletingPathExtension).tag($0) }
                    }.labelsHidden().fixedSize()
                    Button("New…") { name = ""; naming = true }
                }
            }
            if card == Machine.noCard {
                ContentUnavailableView("No card", systemImage: "sdcard", description: Text("The slot’s empty."))
            } else if !formatted {
                ContentUnavailableView("Not formatted", systemImage: "sdcard", description: Text("Games will offer to format it."))
            } else {
                Text("\(15 - free) of 15 blocks used").foregroundStyle(.secondary)
                ProgressView(value: Double(15 - free), total: 15)
                if saves.isEmpty { Text("Nothing saved here yet").foregroundStyle(.secondary).frame(maxWidth: .infinity).padding(.top, 60) }
                ScrollView {
                    VStack(spacing: 6) {
                        ForEach(saves) { s in
                            HStack(spacing: 12) {
                                Group { if let i = s.icon { Image(decorative: i, scale: 1).resizable().interpolation(.none) } else { Image(systemName: "doc").resizable().scaledToFit().padding(6) } }.frame(width: 40, height: 40)
                                VStack(alignment: .leading, spacing: 2) {
                                    Text(s.title).font(.callout.weight(.medium)).lineLimit(2)
                                    Text("\(s.serial) · \(s.blocks) block\(s.blocks == 1 ? "" : "s")").font(.caption).foregroundStyle(.secondary)
                                }
                                Spacer(minLength: 0)
                                Button { deleting = s } label: { Image(systemName: "trash") }.buttonStyle(.borderless).help("Delete this save")
                            }
                            .padding(8).background(.quaternary.opacity(0.5), in: RoundedRectangle(cornerRadius: 9))
                        }
                    }
                }
            }
            if let error { Text(error).foregroundStyle(.red).font(.callout) }
            Spacer(minLength: 0)
        }
        .padding(18)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .task(id: "\(version) \(card) \(machine.cardBusy[slot]) \(machine.isOn)") { await load() }
        .confirmationDialog("Delete “\(deleting?.title ?? "")”?", isPresented: Binding(get: { deleting != nil }, set: { if !$0 { deleting = nil } })) {
            Button("Delete", role: .destructive) { if let s = deleting { delete(s) } }
        } message: { Text("The save is taken off the card. This can’t be undone.") }
        .alert("New Memory Card", isPresented: $naming) {
            TextField("Name", text: $name)
            Button("Create") { create() }
            Button("Cancel", role: .cancel) {}
        }
    }

    private func load() async {
        // From the console, if it's on: the file's a moment behind.
        let d: JSON
        if let h = machine.host { d = (try? await h.answer { [slot] s in s.object("card", ["slot": slot + 1]) }) ?? [:] }
        else { d = (try? Station.command("card", ["path": url.path])) as? JSON ?? ["formatted": FileManager.default.fileExists(atPath: url.path) ? false : true, "free": 15] }
        show(d)
    }
    private func show(_ d: JSON) {
        formatted = d["formatted"] as? Bool ?? false
        free = d["free"] as? Int ?? 0
        saves = (d["saves"] as? [JSON] ?? []).map { s in
            let px = (s["icon"] as? [NSNumber] ?? []).map(\.uint32Value)
            return Save(id: s["block"] as? Int ?? 0, title: s["title"] as? String ?? "", serial: s["serial"] as? String ?? "", blocks: s["blocks"] as? Int ?? 1,
                        icon: px.count == 256 ? CGImage.pixels(px, width: 16, height: 16, alpha: true) : nil)
        }
    }
    private func delete(_ s: Save) {
        error = nil
        Task {
            do {
                if let h = machine.host {
                    let slot = slot, u = url
                    let r = try await h.answer { st -> JSON in
                        let r = try st.command("delete_save", ["slot": slot + 1, "block": s.id]) as? JSON ?? [:]
                        try st.card(slot)?.write(to: u, options: .atomic)
                        return r
                    }
                    show(r)
                } else { show(try Station.command("delete_save", ["path": url.path, "block": s.id]) as? JSON ?? [:]) }
            } catch { self.error = error.localizedDescription }
        }
    }
    private func create() {
        let n = name.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "/", with: "-")
        guard !n.isEmpty else { return }
        let u = Machine.cardFolder.appendingPathComponent(n + ".mcd")
        guard !FileManager.default.fileExists(atPath: u.path) else { error = "There’s already a card called “\(n)”."; return }
        do { try Station.command("new_card", ["path": u.path]); error = nil; machine.chooseCard(slot, n + ".mcd"); version += 1 } catch { self.error = error.localizedDescription }
    }
}
