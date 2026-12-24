import StationKit
import SwiftUI

/// Video memory as it is now: the pictures on screen and being drawn, the
/// textures and their palettes.
struct VRAMView: View {
    @State private var machine = Machine.shared
    @State private var raw: [UInt16] = []
    @State private var whole: CGImage?
    @State private var page: CGImage?
    @State private var gpu: JSON = [:]
    @State private var zoom = 1.0
    @State private var overlays = true
    @State private var at: CGPoint?
    @State private var pageX = 10
    @State private var pageY = 0
    @State private var depth = 4
    @State private var clut = CGPoint(x: 0, y: 480)
    @State private var choosingPalette = false

    var body: some View {
        HSplitView {
            ScrollView([.horizontal, .vertical]) {
                ZStack(alignment: .topLeading) {
                    if let whole { Image(decorative: whole, scale: 1).resizable().interpolation(.none).frame(width: 1024 * zoom, height: 512 * zoom) } else { Color.black.frame(width: 1024 * zoom, height: 512 * zoom) }
                    if overlays { marks }
                }
                .contentShape(Rectangle())
                .onContinuousHover { if case .active(let p) = $0 { at = CGPoint(x: Int(p.x / zoom), y: Int(p.y / zoom)) } else { at = nil } }
                .onTapGesture(coordinateSpace: .local) { p in
                    let x = Int(p.x / zoom), y = Int(p.y / zoom)
                    if choosingPalette || NSEvent.modifierFlags.contains(.option) { clut = CGPoint(x: x & ~15, y: y); choosingPalette = false } else { pageX = x / 64; pageY = y / 256 }
                    drawPage()
                }
            }
            .frame(minWidth: 520, maxWidth: .infinity, minHeight: 400)
            .background(Color(white: 0.12))
            side.frame(width: 300)
        }
        .navigationTitle("Video Memory")
        .navigationSubtitle(at.map { p in "\(Int(p.x)), \(Int(p.y))" + (raw.isEmpty || !(0..<1024).contains(Int(p.x)) || !(0..<512).contains(Int(p.y)) ? "" : String(format: "  =  %04X", raw[Int(p.y) * 1024 + Int(p.x)])) } ?? "1024 × 512, 1 MB")
        .toolbar {
            Toggle(isOn: $overlays) { Label("Show Areas", systemImage: "rectangle.dashed") }.help("Show what’s on screen, where it’s drawing, and the texture page")
            Picker("Zoom", selection: $zoom) { ForEach([0.75, 1, 2, 3, 4], id: \.self) { Text("\($0.formatted())×").tag($0) } }
        }
        .task {
            while !Task.isCancelled {
                if let h = machine.host, let r = try? await h.answer({ s in (s.rawVRAM(), s.object("hardware")["gpu"] as? JSON ?? [:]) }) {
                    raw = r.0
                    gpu = r.1
                    whole = await Task.detached { [raw = r.0] in Self.picture(raw.map(Self.rgba), 1024, 512) }.value
                    drawPage()
                }
                try? await Task.sleep(for: .milliseconds(machine.paused ? 400 : 100))
            }
        }
        .overlay { if !machine.isOn { ContentUnavailableView("The console’s off", systemImage: "power") } }
    }

    nonisolated static func rgba(_ p: UInt16) -> UInt32 {
        let c = { (v: UInt32) in v << 3 | v >> 2 }, p = UInt32(p)
        return 0xFF00_0000 | c(p & 31) | c(p >> 5 & 31) << 8 | c(p >> 10 & 31) << 16
    }
    nonisolated static func picture(_ px: [UInt32], _ w: Int, _ h: Int) -> CGImage? { CGImage.pixels(px, width: w, height: h) }

    private func drawPage() {
        guard raw.count == 1024 * 512 else { return }
        var px = [UInt32](repeating: 0, count: 65536)
        let base = Int(clut.y) * 1024 + Int(clut.x)
        for y in 0..<256 {
            let line = (pageY * 256 + y) * 1024 + pageX * 64
            for x in 0..<256 {
                let v: UInt16
                switch depth {
                case 4: let i = Int(raw[min(line + x / 4, raw.count - 1)] >> UInt16(x % 4 * 4) & 15); v = raw[min(base + i, raw.count - 1)]
                case 8: let i = Int(raw[min(line + x / 2, raw.count - 1)] >> UInt16(x % 2 * 8) & 255); v = raw[min(base + i, raw.count - 1)]
                default: v = raw[min(line + x, raw.count - 1)]
                }
                px[y * 256 + x] = v == 0 ? 0 : Self.rgba(v)
            }
        }
        page = Self.picture(px, 256, 256)
    }

    private var marks: some View {
        let show = gpu["displayStart"] as? [Int] ?? [0, 0], area = gpu["drawArea"] as? [Int] ?? [0, 0, 0, 0]
        let w = gpu["width"] as? Int ?? 0, h = gpu["height"] as? Int ?? 0
        return ZStack(alignment: .topLeading) {
            mark("On screen", .green, show[0], show[1], (gpu["colour24"] as? Bool == true ? w * 3 / 2 : w), h)
            mark("Drawing", .yellow, area[0], area[1], area[2] - area[0] + 1, area[3] - area[1] + 1)
            mark("Texture", .cyan, pageX * 64, pageY * 256, depth == 4 ? 64 : depth == 8 ? 128 : 256, 256)
            mark("", .pink, Int(clut.x), Int(clut.y), depth == 8 ? 256 : 16, 1)
        }
        .allowsHitTesting(false)
    }
    private func mark(_ name: String, _ c: Color, _ x: Int, _ y: Int, _ w: Int, _ h: Int) -> some View {
        Rectangle().strokeBorder(c, lineWidth: 1.5)
            .overlay(alignment: .topLeading) { Text(name).font(.system(size: 10, weight: .bold)).foregroundStyle(.black).padding(.horizontal, name.isEmpty ? 0 : 3).background(c).fixedSize() }
            .frame(width: max(2, Double(w) * zoom), height: max(2, Double(h) * zoom))
            .offset(x: Double(x) * zoom, y: Double(y) * zoom)
    }

    private var side: some View {
        Form {
            Section("Texture Page") {
                ZStack {
                    Canvas { c, s in for y in 0..<16 { for x in 0..<16 where (x + y) % 2 == 0 { c.fill(Path(CGRect(x: Double(x) * s.width / 16, y: Double(y) * s.height / 16, width: s.width / 16, height: s.height / 16)), with: .color(.gray.opacity(0.25))) } } }
                    if let page { Image(decorative: page, scale: 1).resizable().interpolation(.none) }
                }
                .aspectRatio(1, contentMode: .fit)
                Picker("Colours", selection: $depth) { Text("16").tag(4); Text("256").tag(8); Text("32,768").tag(15) }.onChange(of: depth) { drawPage() }
                Stepper("Across \(pageX * 64)", value: $pageX, in: 0...15).onChange(of: pageX) { drawPage() }
                Stepper("Down \(pageY * 256)", value: $pageY, in: 0...1).onChange(of: pageY) { drawPage() }
            }
            if depth != 15 {
                Section("Palette") {
                    LabeledContent("At", value: "\(Int(clut.x)), \(Int(clut.y))")
                    HStack(spacing: 0) {
                        ForEach(0..<16) { i in
                            let v = raw.isEmpty ? 0 : raw[min(Int(clut.y) * 1024 + Int(clut.x) + i, raw.count - 1)]
                            Rectangle().fill(Color(red: Double(v & 31) / 31, green: Double(v >> 5 & 31) / 31, blue: Double(v >> 10 & 31) / 31)).frame(height: 18)
                        }
                    }
                    Toggle("Choose from the picture", isOn: $choosingPalette)
                }
            }
            Text("Click a part of memory to see it as a texture. Option-click to choose its palette.").font(.callout).foregroundStyle(.secondary)
        }
        .formStyle(.grouped)
    }
}
