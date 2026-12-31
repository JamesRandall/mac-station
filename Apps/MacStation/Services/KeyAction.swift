import StationKit
import Foundation
#if os(macOS)
import Carbon.HIToolbox
#endif

/// What a key does: a button, or a stick pushed one way.
enum KeyAction: String, CaseIterable, Identifiable, Codable {
    case up, down, left, right, cross, circle, square, triangle, l1, r1, l2, r2, l3, r3, start, select
    case leftStickUp, leftStickDown, leftStickLeft, leftStickRight, rightStickUp, rightStickDown, rightStickLeft, rightStickRight
    var id: String { rawValue }

    var button: PadButtons? { PadButtons(name: rawValue) }
    /// Which stick axis (as PadState orders them) and which way.
    var axis: (Int, UInt8)? {
        switch self {
        case .rightStickLeft: (0, 0)
        case .rightStickRight: (0, 255)
        case .rightStickUp: (1, 0)
        case .rightStickDown: (1, 255)
        case .leftStickLeft: (2, 0)
        case .leftStickRight: (2, 255)
        case .leftStickUp: (3, 0)
        case .leftStickDown: (3, 255)
        default: nil
        }
    }
    var name: String {
        switch self {
        case .l1, .r1, .l2, .r2, .l3, .r3: rawValue.uppercased()
        case .up, .down, .left, .right: "D-pad \(rawValue)"
        case .cross: "Cross ✕"
        case .circle: "Circle ○"
        case .square: "Square □"
        case .triangle: "Triangle △"
        case .start, .select: rawValue.capitalized
        default: rawValue.replacingOccurrences(of: "([A-Z])", with: " $1", options: .regularExpression).lowercased().capitalizedFirst
        }
    }

    static let standard: [UInt16: KeyAction] = {
        let l: [(Int, KeyAction)] = [
        (kVK_UpArrow, .up), (kVK_DownArrow, .down), (kVK_LeftArrow, .left), (kVK_RightArrow, .right), (kVK_ANSI_X, .cross), (kVK_ANSI_C, .circle),
        (kVK_ANSI_Z, .square), (kVK_ANSI_S, .triangle), (kVK_ANSI_A, .l1), (kVK_ANSI_D, .r1), (kVK_ANSI_Q, .l2), (kVK_ANSI_E, .r2),
        (kVK_Return, .start), (kVK_Space, .select), (kVK_ANSI_I, .leftStickUp), (kVK_ANSI_K, .leftStickDown), (kVK_ANSI_J, .leftStickLeft), (kVK_ANSI_L, .leftStickRight),
        ]
        return Dictionary(uniqueKeysWithValues: l.map { (UInt16($0.0), $0.1) })
    }()

    static func load() -> [UInt16: KeyAction] {
        guard let d = AppSettings.store.data(forKey: "keyMap"), let m = try? JSONDecoder().decode([UInt16: KeyAction].self, from: d) else { return standard }
        return m
    }
    static func save(_ m: [UInt16: KeyAction]) { AppSettings.store.set(try? JSONEncoder().encode(m), forKey: "keyMap") }
}

extension String {
    var capitalizedFirst: String { trimmingCharacters(in: .whitespaces).prefix(1).uppercased() + trimmingCharacters(in: .whitespaces).dropFirst() }
}
