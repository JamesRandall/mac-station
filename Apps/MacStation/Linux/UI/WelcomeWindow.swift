import StationKit
import CGtk
import Foundation

/// The first thing MacStation shows (unless Preferences says otherwise): its
/// three parts, the console, the Game Library and the debugger, and things
/// worth trying.
@MainActor
enum WelcomeWindow {
    private static var m: Machine { .shared }
    private static func go(_ run: () -> Void) { run(); Windows.dismiss(.welcome) }

    static func make() -> Window {
        let hero = Box(.horizontal, spacing: 32) {
            Box(.vertical, spacing: 12) {
                Label("Welcome to", style: "title-2", "dim-label").xalign(0)
                Label(App.name, style: "hero").xalign(0)
                Label("The PlayStation, on your computer. Put a disc in and play, look through your library, or take the whole machine apart while it runs.", style: "title-4", "dim-label").xalign(0).wrap().maxWidthChars(48)
                ShapeStripe.make(20).align(horizontal: GTK_ALIGN_START)
            }.expand(horizontal: true).align(vertical: GTK_ALIGN_CENTER)
            PolygonScreen.make().align(vertical: GTK_ALIGN_CENTER)
        }
        let cards = Box(.horizontal, spacing: 18) {
            card("first", "The Console", "Starts with OpenBIOS, the free BIOS that comes with \(App.name), or your own. Plug in a DualShock, or play from the keyboard. Rewind when it goes wrong.", Art.disc()) {
                if let g = GameLibrary.shared.recent.first { Button("Continue \(g.title)") { go { m.open(g.url, resume: m.hasResume(g.info)) } }.tooltip("Pick up where you left off") }
                Button("Switch On") { go { Windows.open(.console) } }.tooltip("The console without a disc")
                Button("Open a Disc…") { m.openDisc() }.style("first").tooltip("CUE and BIN, CHD, ISO, or a program: PS-X EXE or ELF")
            }
            card("second", "Game Library", "Drag in your disc images, or a whole folder of them, and they’re sorted, named and ready. With the PlayStation Classics, a Top 25 to look out on your shelves.", Art.covers()) {
                Button("Browse Games") { go { Windows.open(.library) } }.style("second")
            }
            card("third", "The Debugger", "Step forwards, or backwards. Watch memory, look inside video memory, silence a voice, patch code as it runs, and see which function is eating the frame.", Art.code()) {
                Button("Look at Video Memory") { go { Windows.open(.console); Windows.open(.vram) } }
                Button("Open the Debugger") { go { Windows.open(.console); Windows.open(.debugger) } }.style("third")
            }
        }.homogeneous()
        let explore = Box(.horizontal, spacing: 12) {
            tile("network-server-symbolic", "Let an AI drive", "Connect an agent with MCP") { Windows.open(.agentSetup) }
            tile("media-flash-symbolic", "Memory cards", "See what’s saved on them") { Windows.open(.cards) }
            tile("application-x-firmware-symbolic", "Your own BIOS", "Add one, or keep OpenBIOS") { Windows.open(.bios) }
            tile("starred-symbolic", "What’s new in \(WhatsNew.version)", "Everything in this version", new: WhatsNew.unseen) { Windows.open(.whatsNew) }
        }.homogeneous()
        let all = LaunchScreen.allCases
        let launch = DropDown(all.map(\.title), selected: all.firstIndex(of: LaunchScreen.preference) ?? 0) { AppSettings.store.set(all[$0].rawValue, forKey: LaunchScreen.key) }
        let footer = Box(.horizontal, spacing: 10) {
            Label("When \(App.name) opens, show", style: "dim-label")
            launch
            Spacer()
            Label("Menu ▸ Welcome to \(App.name) brings this back.", style: "dim-label")
        }
        let body = Box(.vertical, spacing: 24) { hero; cards; Label("Things to Try", style: "heading", "dim-label").xalign(0); explore; footer }.margin(top: 0, bottom: 22, start: 36, end: 36)
        let w = toolWindow("Welcome to \(App.name)", 1080, 960, header: HeaderBar(title: Label("")), ScrolledWindow(body, horizontal: GTK_POLICY_NEVER).expand())
        w.style("home")
        // (It's dark whatever the rest of the desktop is.)
        w.minimumSize(width: 900, height: 480)
        body.onDropFiles { u, _, _ in
            guard let f = u.first(where: Machine.canOpen) else { return false }
            go { m.open(f) }
            return true
        }
        // A disc chosen from here has gone in.
        let before = m.timesOn
        w.track { if m.timesOn != before { MainLoop.after(0) { w.close() } } }
        return w
    }

    private static func card(_ style: String, _ title: String, _ blurb: String, _ art: Widget, @WidgetList _ actions: () -> [Widget]) -> Widget {
        Box(.vertical, spacing: 12) {
            art.size(height: 132)
            Label(title, style: "title-2").xalign(0)
            Label(blurb, style: "dim-label").xalign(0).wrap().align(vertical: GTK_ALIGN_START).expand(vertical: true)
            Box(.vertical, spacing: 8, actions)
        }.style("home-card", style)
    }
    private static func tile(_ icon: String, _ title: String, _ detail: String, new: Bool = false, _ run: @escaping () -> Void) -> Widget {
        Button(child: Box(.horizontal, spacing: 12) {
            Icon(icon, size: 22)
            Box(.vertical, spacing: 2) { Label(title, style: "heading").xalign(0).ellipsize(); Label(detail, style: "caption", "dim-label").xalign(0).ellipsize() }.expand(horizontal: true)
            if new { Label("New", style: "new").align(vertical: GTK_ALIGN_CENTER) }
        }, run).style("explore")
    }
}

/// Something that moves, drawn so many times a second while it can be seen.
@MainActor
func moving(_ width: Int32, _ height: Int32, _ perSecond: Double, _ draw: @escaping @MainActor (Cairo, Double, Double, Double) -> Void) -> DrawingArea {
    let from = Date.now.timeIntervalSinceReferenceDate.truncatingRemainder(dividingBy: 3600), started = CACurrentMediaTime()
    let d = DrawingArea(width: width, height: height) { c, w, h in draw(c, w, h, from + CACurrentMediaTime() - started) }
    var last = 0.0
    d.onTick { _ in
        let t = CACurrentMediaTime()
        if t - last >= 1 / perSecond - 0.004 { last = t; d.queueDraw() }
        return true
    }
    return d.canTarget(false)
}

/// Four shapes, for the four buttons.
@MainActor
enum ShapeStripe {
    static func make(_ s: Double) -> Widget {
        DrawingArea(width: Int32(s * 6.4), height: Int32(s * 1.2)) { c, _, h in
            cairo_set_line_join(c.context, CAIRO_LINE_JOIN_ROUND)
            cairo_set_line_cap(c.context, CAIRO_LINE_CAP_ROUND)
            let r = s * 0.45, y = h / 2, x = { (i: Double) in s * 0.55 + i * s * 1.75 }
            c.paint(Look.triangle); c.move(x(0), y - r); c.line(x(0) + r, y + r * 0.85); c.line(x(0) - r, y + r * 0.85); cairo_close_path(c.context); c.stroke(width: s * 0.13)
            c.paint(Look.circle); c.circle(x(1), y, radius: r); c.stroke(width: s * 0.13)
            c.paint(Look.cross); c.move(x(2) - r * 0.85, y - r * 0.85); c.line(x(2) + r * 0.85, y + r * 0.85); c.move(x(2) + r * 0.85, y - r * 0.85); c.line(x(2) - r * 0.85, y + r * 0.85); c.stroke(width: s * 0.13)
            c.paint(Look.square); c.rectangle(x(3) - r * 0.9, y - r * 0.9, r * 1.8, r * 1.8); c.stroke(width: s * 0.13)
        }.canTarget(false)
    }
}

extension Cairo {
    /// Fills what's been drawn, from one colour in the middle to another round the edge.
    func glow(_ x: Double, _ y: Double, _ radius: Double, _ colours: [(Paint, Double)]) {
        let p = cairo_pattern_create_radial(x, y, 0, x, y, radius)
        for (i, c) in colours.enumerated() { cairo_pattern_add_color_stop_rgba(p, Double(i) / Double(max(1, colours.count - 1)), c.0.r, c.0.g, c.0.b, c.1) }
        cairo_set_source(context, p)
        cairo_fill(context)
        cairo_pattern_destroy(p)
    }
}

/// What the console was for: flat-shaded triangles, wobbling a little as
/// theirs did, on a television.
@MainActor
enum PolygonScreen {
    // An icosahedron.
    private static let points: [SIMD3<Double>] = {
        let g = (1 + 5.0.squareRoot()) / 2
        return [[-1, g, 0], [1, g, 0], [-1, -g, 0], [1, -g, 0], [0, -1, g], [0, 1, g], [0, -1, -g], [0, 1, -g], [g, 0, -1], [g, 0, 1], [-g, 0, -1], [-g, 0, 1]]
    }()
    private static let faces = [[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
                                [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]]

    static func make() -> Widget {
        moving(420, 270, 30) { c, w, h, t in
            c.color(0.2, 0.2, 0.2); c.roundedRectangle(0, 0, w, h, radius: 20); c.fill()
            c.save()
            c.roundedRectangle(10, 10, w - 20, h - 20, radius: 14)
            c.clip()
            c.translate(10, 10)
            draw(c, w - 20, h - 20, t)
            c.restore()
            c.color(1, 1, 1, 0.14); c.roundedRectangle(10.5, 10.5, w - 21, h - 21, radius: 14); c.stroke(width: 1)
        }.accessibleLabel("A turning shape made of flat triangles")
    }

    private static func draw(_ c: Cairo, _ w: Double, _ h: Double, _ t: Double) {
        // At the console's resolution: every corner lands on a whole pixel.
        let px = w / 160
        func snap(_ x: Double, _ y: Double) -> (x: Double, y: Double) { ((x / px).rounded() * px, (y / px).rounded() * px) }
        func line(_ a: (x: Double, y: Double), _ b: (x: Double, y: Double), _ alpha: Double) {
            c.color(0.35, 0.8, 0.95, alpha); c.move(a.x, a.y); c.line(b.x, b.y); c.stroke(width: px * 0.8)
        }
        for i in 0...Int(h / px / 2) {
            let f = Double(i) / (h / px / 2)
            c.color(0.05 + f * 0.1, 0.05, 0.2 + f * 0.25); c.rectangle(0, Double(i) * px * 2, w, px * 2 + 0.5); c.fill()
        }
        // A floor going away.
        for i in 0..<9 {
            let z = (Double(i) + t.truncatingRemainder(dividingBy: 1)) / 9, y = h * (0.62 + 0.4 * z * z)
            line(snap(0, y), snap(w, y), 0.15 + z * 0.4)
        }
        for i in -7...7 { line(snap(w * (0.5 + Double(i) * 0.05), h * 0.62), snap(w * (0.5 + Double(i) * 0.22), h), 0.35) }
        let (a, b) = (t * 0.7, t * 0.43)
        let turned = points.map { p -> SIMD3<Double> in
            let q = SIMD3(p.x * cos(a) + p.z * sin(a), p.y, p.z * cos(a) - p.x * sin(a))
            return SIMD3(q.x, q.y * cos(b) - q.z * sin(b), q.z * cos(b) + q.y * sin(b))
        }
        let flat = turned.map { p -> (x: Double, y: Double) in
            let s = h * 0.95 / (p.z + 6)
            return snap(w / 2 + p.x * s, h * (0.46 + 0.025 * sin(t * 1.7)) + p.y * s)
        }
        // Back to front, as an ordering table would have it.
        let far = faces.map { f in f.reduce(0.0) { $0 + turned[$1].z } }, colours = [Look.triangle, Look.circle, Look.cross, Look.square]
        for n in faces.indices.sorted(by: { far[$0] > far[$1] }) {
            let f = faces[n], u = turned[f[1]] - turned[f[0]], v = turned[f[2]] - turned[f[0]]
            let normal = SIMD3(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x)
            let light = max(0, -(normal * SIMD3(0.4, 0.6, 0.7)).sum() / 4.2) * 0.8 + 0.2, k = colours[n % 4]
            let part = { (v: Double) in min(1, (v * light * 31).rounded() / 31) }
            c.color(part(k.r), part(k.g), part(k.b))
            c.move(flat[f[0]].x, flat[f[0]].y); c.line(flat[f[1]].x, flat[f[1]].y); c.line(flat[f[2]].x, flat[f[2]].y)
            c.fill()
        }
        c.color(0, 0, 0, 0.22)
        for y in stride(from: 0.0, to: h, by: 3) { c.rectangle(0, y, w, 1) }
        c.fill()
    }
}

@MainActor
private enum Art {
    private static func back(_ c: Cairo, _ w: Double, _ h: Double, _ a: Paint, _ b: Paint, _ from: Double = 0.35, _ to: Double = 0.2) {
        c.roundedRectangle(0, 0, w, h, radius: 12)
        c.clip()
        c.rectangle(0, 0, w, h)
        c.shade((0, 0), (w, h), [(a, from), (b, to)])
    }

    /// A disc, turning.
    static func disc() -> Widget {
        moving(200, 132, 30) { c, w, h, t in
            back(c, w, h, Look.blue, Look.indigo, 0.4, 0.08)
            c.save()
            c.translate(w / 2, h / 2 + 42)
            // (Theirs were black underneath.)
            c.color(0, 0, 0, 0.35); c.circle(0, 3, radius: 98); c.fill()
            c.color(0.06, 0.06, 0.06); c.circle(0, 0, radius: 95); c.fill()
            cairo_rotate(c.context, t * 40 * .pi / 180)
            // The light on it, round and round: a wedge at a time.
            let shine: [(Paint, Double)?] = [nil, (Paint(0.35, 0.8, 0.95), 0.55), nil, (Paint(0.69, 0.32, 0.87), 0.5), nil, (Look.pink, 0.35), nil], n = 160
            for i in 0..<n {
                let at = Double(i) / Double(n) * 6, a = shine[Int(at)], b = shine[Int(at) + 1], part = at - at.rounded(.down)
                guard let p = b ?? a else { continue }
                c.paint(p.0, p.1 * (b == nil ? 1 - part : part))
                c.move(0, 0)
                cairo_arc(c.context, 0, 0, 95, Double(i) / Double(n) * 2 * .pi, Double(i + 1) / Double(n) * 2 * .pi)
                c.fill()
            }
            c.color(1, 1, 1, 0.05)
            for i in 1..<6 { c.circle(0, 0, radius: 95 - Double(i) * 12); c.stroke(width: 1) }
            c.color(0.75, 0.75, 0.75); c.circle(0, 0, radius: 26); c.fill()
            c.color(0.1, 0.13, 0.25); c.circle(0, 0, radius: 10); c.fill()
            c.restore()
        }
    }

    /// Some covers, fanned out: the user's own, or the Classics'.
    static func covers() -> Widget {
        let l = GameLibrary.shared, mine = l.games.filter { l.cover($0) != nil }.prefix(5)
        let all: [Cover.What] = mine.count >= 5 ? mine.map { .of($0) } : [7, 2, 0, 1, 8].map { .of(Classic.all[$0]) }
        return DrawingArea(width: 200, height: 132) { c, w, h in
            back(c, w, h, Look.pink, Paint(1, 0.58, 0), 0.32, 0.05)
            for i in [0, 4, 1, 3, 2] {
                let place = Double(i) - 2
                c.save()
                c.translate(w / 2 + place * 42, h / 2 + 48 + abs(place) * 7)
                cairo_rotate(c.context, place * 9 * .pi / 180)
                c.translate(-42, -84)
                c.color(0, 0, 0, 0.35); c.roundedRectangle(-2, 0, 88, 88, radius: 7); c.fill()
                c.roundedRectangle(0, 0, 84, 84, radius: 5)
                c.clip()
                Cover.draw(c, all[i], 84, 84)
                c.restore()
            }
        }.canTarget(false)
    }

    /// Code scrolling past a breakpoint.
    private static let lines = ["lui     v0, 0x1F80", "lw      a0, 0x1814(v0)", "jal     DrawOTag", "addiu   a0, s0, 0x40", "lw      t0, 8(sp)", "rtps", "mfc2    t1, sxy2", "sw      t1, 0(s1)", "bnez    t0, loop", "addiu   s1, s1, 4", "jr      ra", "nop"]
    static func code() -> Widget {
        moving(200, 132, 4) { c, w, h, t in
            back(c, w, h, Look.teal, Look.triangle, 0.32, 0.04)
            for row in 0..<7 {
                let i = (Int(t / 0.8) + row) % lines.count, y = h / 2 + (Double(row) - 3.5) * 18, font = "Monospace 12px"
                if row == 3 { c.paint(Look.teal); c.rectangle(0, y, w, 18); c.fill() }
                if i == 5 { c.color(1, 0.25, 0.25); c.circle(16, y + 9, radius: 4); c.fill() }
                if row == 3 { c.color(0, 0, 0, 0.55) } else { c.color(1, 1, 1, 0.35) }
                c.text(String(format: "%08X", 0x8001_2A40 + i * 4), x: 28, y: y + 1, font: font)
                if row == 3 { c.color(0, 0, 0) } else { c.color(1, 1, 1, 0.85) }
                c.text(lines[i], x: 98, y: y + 1, font: font)
            }
        }
    }
}
