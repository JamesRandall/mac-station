import SwiftUI

/// The first thing MacStation shows (unless Settings says otherwise): its
/// three parts, the console, the Game Library and the debugger, and things
/// worth trying. (After MacBeeb's and MacArch's.)
struct WelcomeScreen: View {
    static let title = "Welcome to MacStation"
    @AppStorage(LaunchScreen.key, store: AppSettings.store) private var launch = LaunchScreen.preference
    @State private var library = GameLibrary.shared
    @State private var unseen = WhatsNew.unseen

    var body: some View {
        VStack(alignment: .leading, spacing: 26) {
            hero
            HStack(alignment: .top, spacing: 18) { consoleCard; gamesCard; debugCard }
                .fixedSize(horizontal: false, vertical: true)
            explore
            footer
        }
        .padding(.horizontal, 36).padding(.top, 30).padding(.bottom, 22)
        .frame(width: 1060)
        .background(HomeBackground())
        .preferredColorScheme(.dark)
        .dropDestination(for: URL.self) { urls, _ in
            guard let u = urls.first(where: Machine.canOpen) else { return false }
            go { Machine.shared.open(u) }
            return true
        }
    }

    private func go(_ action: () -> Void) {
        action()
        Windows.dismiss?(id: Windows.ID.welcome.rawValue)
    }

    // MARK: Hero

    private var hero: some View {
        HStack(alignment: .center, spacing: 32) {
            VStack(alignment: .leading, spacing: 12) {
                Text("Welcome to").font(.title2.weight(.medium)).foregroundStyle(.secondary)
                Text("MacStation")
                    .font(.system(size: 64, weight: .heavy, design: .rounded))
                    .foregroundStyle(LinearGradient(colors: [.white, Color(white: 0.78)], startPoint: .top, endPoint: .bottom))
                Text("The PlayStation, on your Mac. Put a disc in and play, look through your library, or take the whole machine apart while it runs.")
                    .font(.title3).foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
                    .frame(maxWidth: 470, alignment: .leading)
                ShapeStripe().padding(.top, 4)
            }
            Spacer(minLength: 0)
            PolygonScreen().frame(width: 400, height: 250)
        }
    }

    // MARK: The three parts

    private var consoleCard: some View {
        WelcomeCard(colour: .blue, symbol: "playstation.logo", fallback: "gamecontroller", title: "The Console",
                    blurb: "Starts with OpenBIOS, the free BIOS that comes with MacStation, or your own. Plug in a DualShock, or play from the keyboard. Rewind when it goes wrong.") {
            DiscArt()
        } actions: {
            if let g = library.recent.first {
                Button { go { Machine.shared.open(g.url, resume: Machine.shared.hasResume(g.info)) } } label: {
                    Label("Continue \(g.title)", systemImage: "play.fill").lineLimit(1).frame(maxWidth: .infinity)
                }
                .buttonStyle(.bordered).controlSize(.large)
                .help("Pick up where you left off")
            }
            Button { go { Windows.open(.console) } } label: { Label("Switch On", systemImage: "power").frame(maxWidth: .infinity) }
                .buttonStyle(.bordered).controlSize(.large)
                .help("The console without a disc")
            Button { let m = Machine.shared; m.openDisc(); if m.isOn { go {} } } label: { Label("Open a Disc…", systemImage: "opticaldisc").frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent).tint(.blue).controlSize(.large)
                .help("CUE and BIN, CHD, ISO, or a program: PS-X EXE or ELF")
        }
    }

    private var gamesCard: some View {
        WelcomeCard(colour: .pink, symbol: "books.vertical", title: "Game Library",
                    blurb: "Drag in your disc images, or a whole folder of them, and they’re sorted, named and ready. With the PlayStation Classics, a Top 25 to look out on your shelves.") {
            CoverFan()
        } actions: {
            Button { go { Windows.open(.library) } } label: { Label("Browse Games", systemImage: "gamecontroller").frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent).tint(.pink).controlSize(.large)
        }
    }

    private var debugCard: some View {
        WelcomeCard(colour: .teal, symbol: "ladybug", title: "The Debugger",
                    blurb: "Step forwards, or backwards. Watch memory, look inside video memory, silence a voice, patch code as it runs, and see which function is eating the frame.") {
            CodeArt()
        } actions: {
            Button { go { Windows.open(.console); Windows.open(.vram) } } label: { Label("Look at Video Memory", systemImage: "square.grid.3x3.square").frame(maxWidth: .infinity) }
                .buttonStyle(.bordered).controlSize(.large)
            Button { go { Windows.open(.console); Windows.open(.debugger) } } label: { Label("Open the Debugger", systemImage: "hammer").frame(maxWidth: .infinity) }
                .buttonStyle(.borderedProminent).tint(.teal).controlSize(.large)
        }
    }

    // MARK: Explore

    private var explore: some View {
        VStack(alignment: .leading, spacing: 10) {
            Text("Things to Try").font(.headline).foregroundStyle(.secondary)
            HStack(spacing: 12) {
                ExploreTile(symbol: "brain", colour: .purple, title: "Let an AI drive", detail: "Connect an agent with MCP") { Windows.open(.agentSetup) }
                ExploreTile(symbol: "sdcard", colour: .orange, title: "Memory cards", detail: "See what’s saved on them") { Windows.open(.cards) }
                ExploreTile(symbol: "memorychip", colour: .green, title: "Your own BIOS", detail: "Add one, or keep OpenBIOS") { Windows.open(.bios) }
                ExploreTile(symbol: "gift", colour: .blue, title: "What’s new in \(WhatsNew.version)", detail: "Everything in this version", badge: unseen ? "New" : nil) {
                    unseen = false
                    Windows.open(.whatsNew)
                }
            }
        }
    }

    private var footer: some View {
        HStack(spacing: 10) {
            Text("When MacStation opens, show").foregroundStyle(.secondary)
            Picker("When MacStation opens, show", selection: $launch) { ForEach(LaunchScreen.allCases) { Text($0.title).tag($0) } }.labelsHidden().fixedSize()
            Spacer()
            Text("Window ▸ Welcome to MacStation brings this back.").font(.callout).foregroundStyle(.tertiary)
        }
    }
}

// MARK: - Pieces

private struct WelcomeCard<Art: View, Actions: View>: View {
    let colour: Color
    let symbol: String
    var fallback: String?
    let title: String
    let blurb: String
    @ViewBuilder var art: Art
    @ViewBuilder var actions: Actions
    @State private var hovering = false

    var body: some View {
        VStack(alignment: .leading, spacing: 14) {
            art.frame(height: 132).frame(maxWidth: .infinity).clipShape(RoundedRectangle(cornerRadius: 12))
            HStack(spacing: 8) {
                Image(systemName: NSImage(systemSymbolName: symbol, accessibilityDescription: nil) == nil ? fallback ?? "square" : symbol).foregroundStyle(colour)
                Text(title).font(.title2.weight(.bold))
            }
            Text(blurb).font(.callout).foregroundStyle(.secondary).fixedSize(horizontal: false, vertical: true)
            Spacer(minLength: 0)
            VStack(spacing: 8) { actions }
        }
        .padding(16)
        .frame(maxWidth: .infinity, maxHeight: .infinity, alignment: .topLeading)
        .background { RoundedRectangle(cornerRadius: 18).fill(.white.opacity(hovering ? 0.085 : 0.055)) }
        .overlay {
            RoundedRectangle(cornerRadius: 18)
                .strokeBorder(LinearGradient(colors: [colour.opacity(hovering ? 0.9 : 0.45), .white.opacity(0.06)], startPoint: .top, endPoint: .bottom), lineWidth: 1.5)
        }
        .shadow(color: colour.opacity(hovering ? 0.35 : 0), radius: 22)
        .scaleEffect(hovering ? 1.012 : 1)
        .animation(.snappy(duration: 0.2), value: hovering)
        .onHover { hovering = $0 }
    }
}

private struct ExploreTile: View {
    let symbol: String, colour: Color, title: String, detail: String
    var badge: String?
    let action: () -> Void
    @State private var hovering = false

    var body: some View {
        Button(action: action) {
            HStack(spacing: 12) {
                Image(systemName: symbol).font(.title2).foregroundStyle(colour).frame(width: 30)
                VStack(alignment: .leading, spacing: 2) {
                    Text(title).font(.callout.weight(.semibold)).lineLimit(1)
                    Text(detail).font(.caption).foregroundStyle(.secondary).lineLimit(1)
                }
                Spacer(minLength: 0)
                if let badge { Text(badge).font(.caption.weight(.bold)).padding(.horizontal, 7).padding(.vertical, 3).background(colour, in: Capsule()) }
            }
            .padding(12)
            .frame(maxWidth: .infinity)
            .background(.white.opacity(hovering ? 0.09 : 0.05), in: RoundedRectangle(cornerRadius: 12))
            .overlay { RoundedRectangle(cornerRadius: 12).strokeBorder(colour.opacity(hovering ? 0.7 : 0), lineWidth: 1.5) }
            .contentShape(RoundedRectangle(cornerRadius: 12))
        }
        .buttonStyle(.plain)
        .onHover { hovering = $0 }
        .animation(.snappy(duration: 0.15), value: hovering)
    }
}

private struct HomeBackground: View {
    var body: some View {
        ZStack {
            Color(red: 0.05, green: 0.055, blue: 0.08)
            RadialGradient(colors: [Color.blue.opacity(0.22), .clear], center: UnitPoint(x: 0.05, y: 0), startRadius: 0, endRadius: 520)
            RadialGradient(colors: [Color.pink.opacity(0.13), .clear], center: UnitPoint(x: 1, y: 0.15), startRadius: 0, endRadius: 560)
            RadialGradient(colors: [Color.teal.opacity(0.1), .clear], center: UnitPoint(x: 0.5, y: 1.1), startRadius: 0, endRadius: 600)
        }
        .ignoresSafeArea()
    }
}

/// Four shapes, for the four buttons.
struct ShapeStripe: View {
    var size = 20.0
    var body: some View {
        HStack(spacing: size * 0.7) {
            Image(systemName: "triangle").foregroundStyle(Color(red: 0.25, green: 0.8, blue: 0.65))
            Image(systemName: "circle").foregroundStyle(Color(red: 0.95, green: 0.35, blue: 0.4))
            Image(systemName: "xmark").foregroundStyle(Color(red: 0.45, green: 0.6, blue: 0.95))
            Image(systemName: "square").foregroundStyle(Color(red: 0.9, green: 0.5, blue: 0.8))
        }
        .font(.system(size: size, weight: .semibold))
        .accessibilityHidden(true)
    }
}

/// A disc, spinning, catching the light. (Theirs were black underneath.)
private struct DiscArt: View {
    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30)) { c in
            let t = c.date.timeIntervalSinceReferenceDate
            ZStack {
                LinearGradient(colors: [Color.blue.opacity(0.4), Color.indigo.opacity(0.08)], startPoint: .topLeading, endPoint: .bottomTrailing)
                ZStack {
                    Circle().fill(Color(white: 0.06))
                    Circle().fill(AngularGradient(colors: [.clear, .cyan.opacity(0.55), .clear, .purple.opacity(0.5), .clear, .pink.opacity(0.35), .clear], center: .center, angle: .degrees(t * 40)))
                    ForEach(1..<6) { i in Circle().strokeBorder(.white.opacity(0.05), lineWidth: 1).padding(Double(i) * 12) }
                    Circle().fill(Color(white: 0.75)).frame(width: 52, height: 52)
                    Circle().fill(Color(red: 0.1, green: 0.13, blue: 0.25)).frame(width: 20, height: 20)
                }
                .frame(width: 190, height: 190)
                .shadow(color: .black.opacity(0.6), radius: 14, y: 6)
                .offset(y: 42)
            }
        }
        .accessibilityHidden(true)
    }
}

/// Some covers, fanned out: the user's own, or the Classics'.
private struct CoverFan: View {
    @State private var library = GameLibrary.shared
    var body: some View {
        ZStack {
            LinearGradient(colors: [Color.pink.opacity(0.32), Color.orange.opacity(0.05)], startPoint: .topLeading, endPoint: .bottomTrailing)
            let mine = library.games.filter { library.cover($0) != nil }.prefix(5)
            ForEach(0..<5) { i in
                let place = Double(i) - 2
                Group {
                    if mine.count >= 5 { CoverView(game: mine[i]) } else { DrawnCover(classic: Classic.all[[7, 2, 0, 1, 8][i]]) }
                }
                .frame(width: 84, height: 84)
                .clipShape(RoundedRectangle(cornerRadius: 5))
                .shadow(color: .black.opacity(0.5), radius: 6, y: 3)
                .rotationEffect(.degrees(place * 9), anchor: .bottom)
                .offset(x: place * 42, y: abs(place) * 7 + 6)
                .zIndex(-abs(place))
            }
        }
        .accessibilityHidden(true)
    }
}

/// Code scrolling past a breakpoint.
private struct CodeArt: View {
    static let code = ["lui     v0, 0x1F80", "lw      a0, 0x1814(v0)", "jal     DrawOTag", "addiu   a0, s0, 0x40", "lw      t0, 8(sp)", "rtps", "mfc2    t1, sxy2", "sw      t1, 0(s1)", "bnez    t0, loop", "addiu   s1, s1, 4", "jr      ra", "nop"]
    var body: some View {
        TimelineView(.periodic(from: .now, by: 0.8)) { c in
            let n = Int(c.date.timeIntervalSinceReferenceDate / 0.8)
            ZStack(alignment: .leading) {
                LinearGradient(colors: [Color.teal.opacity(0.32), Color.green.opacity(0.04)], startPoint: .topLeading, endPoint: .bottomTrailing)
                VStack(alignment: .leading, spacing: 2) {
                    ForEach(0..<7) { row in
                        let i = (n + row) % Self.code.count
                        HStack(spacing: 8) {
                            Circle().fill(i == 5 ? Color.red : .clear).frame(width: 8, height: 8)
                            Text(String(format: "%08X", 0x8001_2A40 + i * 4)).foregroundStyle(.white.opacity(0.35))
                            Text(Self.code[i]).foregroundStyle(row == 3 ? Color.black : .white.opacity(0.85))
                            Spacer(minLength: 0)
                        }
                        .padding(.horizontal, 12)
                        .background(row == 3 ? Color.teal : .clear)
                    }
                }
                .font(.system(size: 11.5, weight: .medium, design: .monospaced))
            }
        }
        .accessibilityHidden(true)
    }
}

/// What the console was for: flat-shaded triangles, wobbling a little as
/// theirs did, on a television.
struct PolygonScreen: View {
    // An icosahedron.
    private static let points: [SIMD3<Double>] = {
        let g = (1 + 5.0.squareRoot()) / 2
        return [[-1, g, 0], [1, g, 0], [-1, -g, 0], [1, -g, 0], [0, -1, g], [0, 1, g], [0, -1, -g], [0, 1, -g], [g, 0, -1], [g, 0, 1], [-g, 0, -1], [-g, 0, 1]]
    }()
    private static let faces = [[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8],
                                [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]]

    var body: some View {
        TimelineView(.animation(minimumInterval: 1 / 30)) { c in
            let t = c.date.timeIntervalSinceReferenceDate
            Canvas { g, size in
                // At the console's resolution: every corner lands on a whole pixel.
                let px = size.width / 160
                let snap = { (p: CGPoint) in CGPoint(x: (p.x / px).rounded() * px, y: (p.y / px).rounded() * px) }
                for i in 0..<Int(size.height / px / 2) {
                    let f = Double(i) / (size.height / px / 2)
                    g.fill(Path(CGRect(x: 0, y: Double(i) * px * 2, width: size.width, height: px * 2 + 0.5)), with: .color(Color(red: 0.05 + f * 0.1, green: 0.05, blue: 0.2 + f * 0.25)))
                }
                // A floor going away.
                for i in 0..<9 {
                    let z = (Double(i) + t.truncatingRemainder(dividingBy: 1)) / 9, y = size.height * (0.62 + 0.4 * z * z)
                    g.stroke(Path { $0.move(to: snap(CGPoint(x: 0, y: y))); $0.addLine(to: snap(CGPoint(x: size.width, y: y))) }, with: .color(.cyan.opacity(0.15 + z * 0.4)), lineWidth: px * 0.8)
                }
                for i in -7...7 {
                    g.stroke(Path { $0.move(to: snap(CGPoint(x: size.width * (0.5 + Double(i) * 0.05), y: size.height * 0.62))); $0.addLine(to: snap(CGPoint(x: size.width * (0.5 + Double(i) * 0.22), y: size.height))) }, with: .color(.cyan.opacity(0.35)), lineWidth: px * 0.8)
                }
                let (a, b) = (t * 0.7, t * 0.43)
                let turned = Self.points.map { p -> SIMD3<Double> in
                    let q = SIMD3(p.x * cos(a) + p.z * sin(a), p.y, p.z * cos(a) - p.x * sin(a))
                    return SIMD3(q.x, q.y * cos(b) - q.z * sin(b), q.z * cos(b) + q.y * sin(b))
                }
                let flat = turned.map { p -> CGPoint in
                    let s = size.height * 0.95 / (p.z + 6)
                    return snap(CGPoint(x: size.width / 2 + p.x * s, y: size.height * (0.46 + 0.025 * sin(t * 1.7)) + p.y * s))
                }
                // Back to front, as an ordering table would have it.
                for (n, f) in Self.faces.enumerated().sorted(by: { a, b in a.element.map { turned[$0].z }.reduce(0, +) > b.element.map { turned[$0].z }.reduce(0, +) }) {
                    let u = turned[f[1]] - turned[f[0]], v = turned[f[2]] - turned[f[0]]
                    let normal = SIMD3(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x)
                    let light = max(0, -(normal * SIMD3(0.4, 0.6, 0.7)).sum() / 4.2) * 0.8 + 0.2
                    let base = [SIMD3(0.25, 0.8, 0.65), SIMD3(0.95, 0.35, 0.4), SIMD3(0.45, 0.6, 0.95), SIMD3(0.9, 0.5, 0.8)][n % 4] * light
                    g.fill(Path { p in p.move(to: flat[f[0]]); p.addLine(to: flat[f[1]]); p.addLine(to: flat[f[2]]); p.closeSubpath() },
                           with: .color(Color(red: (base.x * 31).rounded() / 31, green: (base.y * 31).rounded() / 31, blue: (base.z * 31).rounded() / 31)))
                }
                var y = 0.0
                while y < size.height { g.fill(Path(CGRect(x: 0, y: y, width: size.width, height: 1)), with: .color(.black.opacity(0.22))); y += 3 }
            }
        }
        .clipShape(RoundedRectangle(cornerRadius: 14))
        .overlay { RoundedRectangle(cornerRadius: 14).strokeBorder(.white.opacity(0.14), lineWidth: 1) }
        .padding(10)
        .background(RoundedRectangle(cornerRadius: 20).fill(Color(white: 0.2)).shadow(color: .black.opacity(0.6), radius: 18, y: 8))
        .shadow(color: .blue.opacity(0.25), radius: 30)
        .accessibilityElement()
        .accessibilityLabel("A turning shape made of flat triangles")
    }
}

/// What MacStation shows when it opens.
enum LaunchScreen: String, CaseIterable, Identifiable {
    case welcome, console, library
    var id: String { rawValue }
    static let key = "launchScreen"
    var title: String {
        switch self {
        case .welcome: "The Welcome Screen"
        case .console: "The Console"
        case .library: "The Game Library"
        }
    }
    static var preference: LaunchScreen { AppSettings.store.string(forKey: key).flatMap(LaunchScreen.init) ?? .welcome }
    nonisolated static let atLaunch: LaunchScreen = AppSettings.store.string(forKey: key).flatMap(LaunchScreen.init) ?? .welcome
}

/// With the welcome screen as the opening screen, MacStation's a place to
/// come back to: closing the last other window brings it back, and closing
/// that quits.
@MainActor
enum WelcomeReturn {
    static func start() {
        NotificationCenter.default.addObserver(forName: NSWindow.willCloseNotification, object: nil, queue: .main) { note in
            let title = (note.object as? NSWindow)?.title
            MainActor.assumeIsolated {
                guard LaunchScreen.preference == .welcome, !AppSettings.isSelfTest else { return }
                Task { @MainActor in
                    try? await Task.sleep(for: .milliseconds(400))
                    guard !NSApp.windows.contains(where: { $0.isVisible && !($0 is NSPanel) && $0.styleMask.contains(.titled) }) else { return }
                    if title == WelcomeScreen.title { NSApp.terminate(nil) } else { Windows.open(.welcome) }
                }
            }
        }
    }
}
