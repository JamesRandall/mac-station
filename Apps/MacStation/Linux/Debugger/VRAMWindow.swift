import StationKit
import CGtk
import Foundation

/// Video memory as it is now: the pictures on screen and being drawn, the
/// textures and their palettes.
@MainActor
enum VRAMWindow {
    static func make() -> Window { VRAMView().window }
}

@MainActor
private final class VRAMView {
    /// What's asked of the chip, for the areas.
    struct Areas: Sendable { var show = [0, 0], draw = [0, 0, 0, 0], width = 0, height = 0, deep = false }
    private var m: Machine { .shared }
    private var raw: [UInt16] = [], areas = Areas(), zoom = 1.0, overlays = true, at: (x: Int, y: Int)?
    private var pageX = 10, pageY = 0, depth = 4, clut = (x: 0, y: 480), filling = false
    private let picture = DotView(), page = DotView(), title = WindowTitle("Video Memory")
    private let across: SpinRow, down: SpinRow, palette = ActionRow("At", subtitle: "0, 480"), choosing = SwitchRow("Choose from the picture")
    private let swatches: DrawingArea
    private(set) var window: Window!

    init() {
        weak var me: VRAMView?
        swatches = DrawingArea(height: 22) { c, w, h in
            guard let me, me.raw.count == 1024 * 512 else { return }
            for i in 0..<16 {
                let v = me.raw[min(me.clut.y * 1024 + me.clut.x + i, me.raw.count - 1)]
                c.color(Double(v & 31) / 31, Double(v >> 5 & 31) / 31, Double(v >> 10 & 31) / 31)
                c.rectangle(Double(i) * w / 16, 0, w / 16 + 0.5, h)
                c.fill()
            }
        }
        across = SpinRow("Across", subtitle: "640", value: 10, range: 0...15) { if let me, !me.filling { me.pageX = Int($0); me.drawPage() } }
        down = SpinRow("Down", subtitle: "0", value: 0, range: 0...1) { if let me, !me.filling { me.pageY = Int($0); me.drawPage() } }
        me = self
        picture.zoom = 1
        picture.over = { c, x, y in me?.marks(c, x, y) }
        picture.area.contentSize(width: 1024, height: 512)

        // A texture's clear where it's 0: so there's something behind it.
        let checks = DrawingArea(width: 268, height: 268) { c, w, h in
            c.color(0.5, 0.5, 0.5, 0.25)
            for y in 0..<16 { for x in 0..<16 where (x + y) % 2 == 0 { c.rectangle(Double(x) * w / 16, Double(y) * h / 16, w / 16, h / 16) } }
            c.fill()
        }
        let depths = [(4, "16"), (8, "256"), (15, "32,768")], group = PreferencesGroup(title: "Palette") { palette; swatches.margin(top: 8, bottom: 8); choosing }
        let colours = ComboRow("Colours", items: depths.map(\.1)) { [unowned self] in
            depth = depths[$0].0
            group.isVisible = depth != 15
            drawPage()
        }
        let side = Box(.vertical, spacing: 18) {
            Overlay(checks) { page.area }.align(horizontal: GTK_ALIGN_CENTER)
            PreferencesGroup(title: "Texture Page") { colours; across; down }
            group
            Label("Click a part of memory to see it as a texture. Alt-click to choose its palette.", style: "dim-label").xalign(0).wrap()
        }.margin(16)

        let off = StatusPage(icon: "system-shutdown-symbolic", title: "The console’s off").style("background")
        let zooms = [0.75, 1, 2, 3, 4], zoomer = DropDown(zooms.map { "\($0.formatted())×" }, selected: 1) { [unowned self] in zoom = zooms[$0]; picture.zoom = zoom }.tooltip("Zoom")
        let show = ToggleButton(icon: "view-grid-symbolic", isOn: true) { [unowned self] in overlays = $0; picture.area.queueDraw() }.tooltip("Show what’s on screen, where it’s drawing, and the texture page").accessibleLabel("Show Areas")
        let view = ScrolledWindow(picture.area.align(horizontal: GTK_ALIGN_START, vertical: GTK_ALIGN_START)).expand().style("video-back")
        let both = Paned(.horizontal, start: view, end: ScrolledWindow(side, horizontal: GTK_POLICY_NEVER).size(width: 310), position: 1026).resizes(start: true, end: false)
        window = toolWindow("Video Memory", 1340, 620, header: HeaderBar(title: title).end(zoomer).end(show), Overlay(both) { off }.expand())
        window.minimumSize(width: 840, height: 440)
        window.keep(self)

        let motion = MotionController()
        motion.onMotion { [unowned self] x, y in at = picture.dot(x, y); say() }
        motion.onLeave { [unowned self] in at = nil; say() }
        picture.area.add(motion)
        let click = ClickGesture()
        click.onPressed { [unowned self, unowned click] _, x, y in
            guard let p = picture.dot(x, y) else { return }
            if choosing.isOn || click.modifiers.rawValue & GDK_ALT_MASK.rawValue != 0 { clut = (p.x & ~15, p.y); choosing.isOn = false } else { (pageX, pageY) = (p.x / 64, p.y / 256) }
            drawPage()
        }
        picture.area.add(click)
        window.track { [unowned self] in
            _ = m.timesOn
            off.isVisible = !m.isOn
            raw = []
            say()
        }
        poll(both, { [unowned self] in m.paused ? 400 : 100 }, {
            { s in
                let raw = s.rawVRAM(), g = s.object("hardware")["gpu"] as? JSON ?? [:]
                return (raw, CGImage.pixels(raw.map(Self.rgba), width: 1024, height: 512),
                        Areas(show: g["displayStart"] as? [Int] ?? [0, 0], draw: g["drawArea"] as? [Int] ?? [0, 0, 0, 0], width: g["width"] as? Int ?? 0, height: g["height"] as? Int ?? 0, deep: g["colour24"] as? Bool ?? false))
            }
        }) { [unowned self] (r: [UInt16], whole: CGImage?, a: Areas) in
            (raw, areas) = (r, a)
            picture.show(whole)
            drawPage()
        }
        drawPage()
    }

    nonisolated static func rgba(_ p: UInt16) -> UInt32 {
        let p = UInt32(p), r = p & 31, g = p >> 5 & 31, b = p >> 10 & 31
        return 0xFF00_0000 | (r << 3 | r >> 2) | (g << 3 | g >> 2) << 8 | (b << 3 | b >> 2) << 16
    }

    private func say() {
        title.subtitle = at.map { p in "\(p.x), \(p.y)" + (raw.count == 1024 * 512 ? String(format: "  =  %04X", UInt32(raw[p.y * 1024 + p.x])) : "") } ?? "1024 × 512, 1 MB"
    }

    /// The texture page, and all that goes with it.
    private func drawPage() {
        filling = true
        (across.value, down.value) = (Double(pageX), Double(pageY))
        filling = false
        palette.subtitle = "\(clut.x), \(clut.y)"
        adw_action_row_set_subtitle(cast(across.widget), "\(pageX * 64)")
        adw_action_row_set_subtitle(cast(down.widget), "\(pageY * 256)")
        say()
        swatches.queueDraw()
        picture.area.queueDraw()
        guard raw.count == 1024 * 512 else { return page.show(nil) }
        var px = [UInt32](repeating: 0, count: 65536)
        let base = clut.y * 1024 + clut.x, last = raw.count - 1
        for y in 0..<256 {
            let line = (pageY * 256 + y) * 1024 + pageX * 64
            for x in 0..<256 {
                let v: UInt16
                switch depth {
                case 4: v = raw[min(base + Int(raw[min(line + x / 4, last)] >> UInt16(x % 4 * 4) & 15), last)]
                case 8: v = raw[min(base + Int(raw[min(line + x / 2, last)] >> UInt16(x % 2 * 8) & 255), last)]
                default: v = raw[min(line + x, last)]
                }
                px[y * 256 + x] = v == 0 ? 0 : Self.rgba(v)
            }
        }
        page.show(CGImage.pixels(px, width: 256, height: 256, alpha: true))
    }

    private func marks(_ c: Cairo, _ across: Double, _ down: Double) {
        guard overlays else { return }
        func mark(_ name: String, _ p: Paint, _ x: Int, _ y: Int, _ w: Int, _ h: Int) {
            let (x, y, w, h) = (Double(x) * across, Double(y) * down, max(2, Double(w) * across), max(2, Double(h) * down))
            c.paint(p)
            c.rectangle(x + 0.75, y + 0.75, max(0.5, w - 1.5), max(0.5, h - 1.5))
            c.stroke(width: 1.5)
            guard !name.isEmpty else { return }
            let font = "Sans Bold 10px", size = c.measure(name, font: font)
            c.rectangle(x, y, size.width + 6, size.height)
            c.fill()
            c.color(0, 0, 0)
            c.text(name, x: x + 3, y: y, font: font)
        }
        let a = areas
        mark("On screen", Paint(0.2, 0.82, 0.35), a.show[0], a.show[1], a.deep ? a.width * 3 / 2 : a.width, a.height)
        mark("Drawing", Paint(1, 0.84, 0.1), a.draw[0], a.draw[1], a.draw[2] - a.draw[0] + 1, a.draw[3] - a.draw[1] + 1)
        mark("Texture", Paint(0.35, 0.8, 0.95), pageX * 64, pageY * 256, depth == 4 ? 64 : depth == 8 ? 128 : 256, 256)
        mark("", Paint(1, 0.3, 0.5), clut.x, clut.y, depth == 8 ? 256 : 16, 1)
    }
}
