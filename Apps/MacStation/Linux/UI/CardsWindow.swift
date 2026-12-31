import StationKit
import CGtk
import Foundation

/// The memory cards: which is in each slot, and what's on it.
@MainActor
enum CardsWindow {
    static func make() -> Window {
        let all = (0..<2).map(CardPane.init)
        // (A change to what's in one can change what's in the other.)
        for p in all { p.changed = { for p in all { p.load() } } }
        let bar = HeaderBar()
        bar.end(Button(icon: "folder-open-symbolic") { Launcher.open(Machine.cardFolder) }.tooltip("Show the cards’ files in Files"))
        let w = toolWindow("Memory Cards", 800, 540, header: bar, Box(.horizontal) { all[0].box; Box(.vertical) { all[1].box }.style("beside") }.homogeneous())
        w.minimumSize(width: 700, height: 440)
        return w
    }
}

@MainActor
private final class CardPane {
    private struct Save: Equatable { var id: Int, title: String, serial: String, blocks: Int, icon: [UInt32] }
    let slot: Int
    let box = Box(.vertical, spacing: 12).margin(18).expand()
    var changed: () -> Void = {}
    private var m: Machine { .shared }
    private var s: AppSettings { .shared }
    private var saves: [Save] = []
    private var free = 0, formatted = true, error: String?
    private let picker = DropDown([]), new = Button("New…"), own = Label("", style: "dim-label").ellipsize()
    private let trouble = Label("", style: "error").xalign(0).wrap()
    private let body = Box(.vertical, spacing: 12).expand()
    private var names: [String] = [], shown = "", filling = false

    private var card: String { m.cardName(slot) }
    private var url: URL { Machine.cardFolder.appendingPathComponent(card) }
    private func plain(_ n: String) -> String { (n as NSString).deletingPathExtension }

    init(_ slot: Int) {
        self.slot = slot
        box.keep(self)
        box.append(Box(.horizontal, spacing: 8) {
            Label("Slot \(slot + 1)", style: "title-2")
            ConsoleWindow.light("BUSY", Paint(1, 0.6, 0.1)) { Machine.shared.cardBusy[slot] }
            Spacer()
            own; picker; new
        }.expand(horizontal: true, vertical: false))
        box.append(body)
        box.append(trouble)
        own.tooltip("Each game has its own card: change that in Preferences")
        picker.accessibleLabel("Card")
        picker.object.onChange("selected") { [unowned self] in
            // (Filling it chooses something, for a moment: that isn't anybody's choice.)
            guard !filling, names.indices.contains(picker.selected), names[picker.selected] != card else { return }
            m.chooseCard(slot, names[picker.selected])
            error = nil
            changed()
        }
        new.onClicked { [unowned self] in Ask.words("New Memory Card", nil, "", "C_reate") { self.create($0) } }
        box.track { [unowned self] in
            _ = (m.cardBusy[slot], m.isOn, m.disc?.key, s.cardPerGame)
            MainLoop.after(0) { [weak self] in self?.load() }
        }
    }

    func load() {
        guard card != Machine.noCard else { return show([:]) }
        // From the console, if it's on: the file's a moment behind.
        if let h = m.host {
            let n = slot + 1
            Task { @MainActor [weak self] in
                let d = try? await h.answer { Answer(json: $0.object("card", ["slot": n])) }
                self?.show(d?.json ?? [:])
            }
        } else { show((try? Station.command("card", ["path": url.path])) as? JSON ?? ["formatted": !FileManager.default.fileExists(atPath: url.path), "free": 15]) }
    }
    private struct Answer: @unchecked Sendable { let json: JSON }

    private func show(_ d: JSON) {
        (formatted, free) = (d["formatted"] as? Bool ?? false, d["free"] as? Int ?? 0)
        saves = (d["saves"] as? [JSON] ?? []).map { s in
            Save(id: s["block"] as? Int ?? 0, title: s["title"] as? String ?? "", serial: s["serial"] as? String ?? "", blocks: s["blocks"] as? Int ?? 1, icon: (s["icon"] as? [NSNumber] ?? []).map(\.uint32Value))
        }
        let has = card != Machine.noCard, perGame = slot == 0 && s.cardPerGame && m.disc != nil
        own.isVisible = perGame
        own.text = plain(card)
        picker.isVisible = !perGame
        new.isVisible = !perGame
        names = [Machine.noCard] + Array(Set(m.cards + (has ? [card] : []))).sorted()
        filling = true
        picker.setItems(names.map { $0 == Machine.noCard ? "No Card" : plain($0) }, selected: names.firstIndex(of: card) ?? 0)
        filling = false
        trouble.isVisible = error != nil
        trouble.text = error ?? ""
        // (Made again only if it's different, so that a button isn't taken away as it's pressed.)
        let now = "\(has) \(formatted) \(free) \(saves)"
        guard now != shown else { return }
        shown = now
        body.set {
            if !has {
                StatusPage(icon: "media-flash-symbolic", title: "No card", description: "The slot’s empty.").compact().expand()
            } else if !formatted {
                StatusPage(icon: "media-flash-symbolic", title: "Not formatted", description: "Games will offer to format it.").compact().expand()
            } else {
                Label("\(15 - free) of 15 blocks used", style: "dim-label").xalign(0)
                amount()
                if saves.isEmpty { Label("Nothing saved here yet", style: "dim-label").margin(top: 60).align(horizontal: GTK_ALIGN_CENTER, vertical: GTK_ALIGN_START).expand() } else {
                    ScrolledWindow(Box(.vertical, spacing: 6) { saves.map(row) }, horizontal: GTK_POLICY_NEVER).expand()
                }
            }
        }
    }
    private func amount() -> Widget {
        let b = ProgressBar()
        b.fraction = Double(15 - free) / 15
        return b
    }
    private func row(_ s: Save) -> Widget {
        let delete = Button(icon: "user-trash-symbolic") { [unowned self] in
            Ask.confirm("Delete “\(s.title)”?", "The save is taken off the card. This can’t be undone.", "_Delete") { self.delete(s) }
        }.style("flat").tooltip("Delete this save").align(vertical: GTK_ALIGN_CENTER)
        // (Its own icon: 16 dots by 16.)
        let icon = s.icon.count == 256 ? CGImage.pixels(s.icon, width: 16, height: 16, alpha: true).map { PlatformImage($0) } : nil
        return Box(.horizontal, spacing: 12) {
            if let icon { DrawingArea(width: 40, height: 40) { c, w, h in c.image(icon, x: 0, y: 0, width: w, height: h, smooth: false) }.align(vertical: GTK_ALIGN_CENTER) } else { Icon("text-x-generic-symbolic", size: 28).size(width: 40, height: 40) }
            Box(.vertical, spacing: 2) {
                Label(s.title, style: "heading").xalign(0).ellipsize()
                Label("\(s.serial) · \(s.blocks) block\(s.blocks == 1 ? "" : "s")", style: "caption", "dim-label").xalign(0).ellipsize()
            }.expand(horizontal: true).align(vertical: GTK_ALIGN_CENTER)
            delete
        }.style("save")
    }

    /// From the console, and then its file; or if it's off, from the file.
    private func delete(_ s: Save) {
        error = nil
        do {
            if let h = m.host {
                let (slot, u) = (slot, url)
                show(try h.ask { st -> JSON in
                    let r = try st.command("delete_save", ["slot": slot + 1, "block": s.id]) as? JSON ?? [:]
                    try st.card(slot)?.write(to: u, options: .atomic)
                    return r
                })
            } else { show(try Station.command("delete_save", ["path": url.path, "block": s.id]) as? JSON ?? [:]) }
        } catch { fail(error) }
    }
    private func fail(_ e: Error) { error = e.localizedDescription; load() }
    private func create(_ name: String) {
        let n = name.trimmingCharacters(in: .whitespaces).replacingOccurrences(of: "/", with: "-")
        guard !n.isEmpty else { return }
        let u = Machine.cardFolder.appendingPathComponent(n + ".mcd")
        guard !FileManager.default.fileExists(atPath: u.path) else { return fail(StationError("There’s already a card called “\(n)”.")) }
        do { try Station.command("new_card", ["path": u.path]); error = nil; m.chooseCard(slot, n + ".mcd"); changed() } catch { fail(error) }
    }
}
