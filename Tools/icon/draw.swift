// Draws the app icon's layers:  swiftc Tools/icon/draw.swift -o build/draw-icon && build/draw-icon
// (Apps/MacStation/Resources/AppIcon.icon/icon.json puts them together.)
import AppKit

let out = URL(fileURLWithPath: "Apps/MacStation/Resources/AppIcon.icon/Assets")
let size = 1024.0
func layer(_ name: String, _ draw: (CGContext) -> Void) {
    let c = CGContext(data: nil, width: Int(size), height: Int(size), bitsPerComponent: 8, bytesPerRow: 0, space: CGColorSpace(name: CGColorSpace.sRGB)!, bitmapInfo: CGImageAlphaInfo.premultipliedLast.rawValue)!
    draw(c)
    try! NSBitmapImageRep(cgImage: c.makeImage()!).representation(using: .png, properties: [:])!.write(to: out.appendingPathComponent(name + ".png"))
}
func colour(_ r: Double, _ g: Double, _ b: Double, _ a: Double = 1) -> CGColor { CGColor(srgbRed: r, green: g, blue: b, alpha: a) }
let middle = CGPoint(x: size / 2, y: size / 2)

// A black disc, with light across it.
layer("disc") { c in
    let r = 430.0
    let ring = CGMutablePath()
    ring.addEllipse(in: CGRect(x: middle.x - r, y: middle.y - r, width: r * 2, height: r * 2))
    ring.addEllipse(in: CGRect(x: middle.x - 58, y: middle.y - 58, width: 116, height: 116))
    c.addPath(ring); c.clip(using: .evenOdd)
    c.setFillColor(colour(0.05, 0.05, 0.08)); c.fill(CGRect(x: 0, y: 0, width: size, height: size))
    let sheen: [(Double, (Double, Double, Double))] = [(35, (0.1, 0.85, 1)), (75, (0.55, 0.35, 1)), (215, (0.1, 0.85, 1)), (255, (0.55, 0.35, 1)), (130, (1, 0.35, 0.6)), (310, (1, 0.35, 0.6))]
    for i in 0..<1440 {
        let a = Double(i) / 4
        var (red, green, blue) = (0.05, 0.05, 0.08)
        for (at, k) in sheen {
            let d = min(abs(a - at), 360 - abs(a - at)), s = exp(-d * d / 260) * 0.75
            red += k.0 * s; green += k.1 * s; blue += k.2 * s
        }
        let t = a * .pi / 180, u = (a + 0.4) * .pi / 180
        c.move(to: middle)
        c.addLine(to: CGPoint(x: middle.x + cos(t) * r * 1.1, y: middle.y + sin(t) * r * 1.1))
        c.addLine(to: CGPoint(x: middle.x + cos(u) * r * 1.1, y: middle.y + sin(u) * r * 1.1))
        c.closePath()
        c.setFillColor(colour(min(red, 1), min(green, 1), min(blue, 1))); c.fillPath()
    }
    c.setStrokeColor(colour(1, 1, 1, 0.07)); c.setLineWidth(3)
    for i in 0..<9 { let q = 190.0 + Double(i) * 27; c.strokeEllipse(in: CGRect(x: middle.x - q, y: middle.y - q, width: q * 2, height: q * 2)) }
}

// The shape every console demo had: flat triangles, lit from the top left.
layer("shape") { c in
    let g = (1 + 5.0.squareRoot()) / 2
    let points: [SIMD3<Double>] = [[-1, g, 0], [1, g, 0], [-1, -g, 0], [1, -g, 0], [0, -1, g], [0, 1, g], [0, -1, -g], [0, 1, -g], [g, 0, -1], [g, 0, 1], [-g, 0, -1], [-g, 0, 1]]
    let faces = [[0, 11, 5], [0, 5, 1], [0, 1, 7], [0, 7, 10], [0, 10, 11], [1, 5, 9], [5, 11, 4], [11, 10, 2], [10, 7, 6], [7, 1, 8], [3, 9, 4], [3, 4, 2], [3, 2, 6], [3, 6, 8], [3, 8, 9], [4, 9, 5], [2, 4, 11], [6, 2, 10], [8, 6, 7], [9, 8, 1]]
    let (a, b) = (0.35, 0.3)
    let p = points.map { p -> SIMD3<Double> in
        let q = SIMD3(p.x * cos(a) + p.z * sin(a), p.y, p.z * cos(a) - p.x * sin(a))
        return SIMD3(q.x, q.y * cos(b) - q.z * sin(b), q.z * cos(b) + q.y * sin(b))
    }
    let base: [SIMD3<Double>] = [[0.2, 0.85, 0.68], [1, 0.36, 0.42], [0.42, 0.58, 1], [0.95, 0.5, 0.85]]
    for (n, f) in faces.enumerated() {
        let (u, v) = (p[f[1]] - p[f[0]], p[f[2]] - p[f[0]])
        var m = SIMD3(u.y * v.z - u.z * v.y, u.z * v.x - u.x * v.z, u.x * v.y - u.y * v.x)
        m /= (m * m).sum().squareRoot()
        if (m * p[f[0]]).sum() < 0 { m = -m }
        guard m.z > 0 else { continue }
        let light = 0.35 + 0.75 * max(0, (m * SIMD3(-0.45, 0.65, 0.61)).sum()), k = base[n % 4] * light
        let q = f.map { CGPoint(x: middle.x + p[$0].x * 150, y: middle.y + p[$0].y * 150) }
        c.move(to: q[0]); c.addLine(to: q[1]); c.addLine(to: q[2]); c.closePath()
        let fill = colour(min(k.x, 1), min(k.y, 1), min(k.z, 1))
        c.setFillColor(fill); c.setStrokeColor(fill); c.setLineWidth(1.5); c.setLineJoin(.round)
        c.drawPath(using: .fillStroke)
    }
}
