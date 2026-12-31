import AppKit
import Carbon.HIToolbox
import CoreHaptics
import GameController
import StationKit

extension KeyAction {
    static func keyName(_ code: UInt16) -> String {
        let named: [Int: String] = [
            kVK_UpArrow: "↑", kVK_DownArrow: "↓", kVK_LeftArrow: "←", kVK_RightArrow: "→", kVK_Return: "Return", kVK_Space: "Space", kVK_Tab: "Tab",
            kVK_Delete: "Delete", kVK_Escape: "Esc", kVK_Shift: "Shift", kVK_RightShift: "Right Shift", kVK_Control: "Control", kVK_Option: "Option",
            kVK_RightOption: "Right Option", kVK_ANSI_KeypadEnter: "Enter",
        ]
        if let n = named[Int(code)] { return n }
        guard let source = TISCopyCurrentASCIICapableKeyboardLayoutInputSource()?.takeRetainedValue(),
              let p = TISGetInputSourceProperty(source, kTISPropertyUnicodeKeyLayoutData) else { return "Key \(code)" }
        let data = Unmanaged<CFData>.fromOpaque(p).takeUnretainedValue() as Data
        var dead: UInt32 = 0, n = 0, chars = [UniChar](repeating: 0, count: 4)
        data.withUnsafeBytes {
            _ = UCKeyTranslate($0.bindMemory(to: UCKeyboardLayout.self).baseAddress!, code, UInt16(kUCKeyActionDisplay), 0, UInt32(LMGetKbdType()),
                               OptionBits(kUCKeyTranslateNoDeadKeysBit), &dead, 4, &n, &chars)
        }
        let s = String(utf16CodeUnits: chars, count: n).uppercased()
        return s.trimmingCharacters(in: .whitespacesAndNewlines).isEmpty ? "Key \(code)" : s
    }
}

/// The keyboard and the Mac's game controllers, as the console's two pads.
@MainActor
final class InputCenter {
    static let shared = InputCenter()
    private var keys: Set<UInt16> = []
    private weak var host: EmulatorHost?
    private(set) var controllers: [GCController] = []
    private var haptics: [ObjectIdentifier: (CHHapticEngine, CHHapticPatternPlayer)] = [:]

    private init() {
        for n in [Notification.Name.GCControllerDidConnect, .GCControllerDidDisconnect] {
            NotificationCenter.default.addObserver(forName: n, object: nil, queue: .main) { _ in MainActor.assumeIsolated { InputCenter.shared.refresh() } }
        }
        refresh()
    }

    func attach(_ h: EmulatorHost?) { host = h; update() }

    private func refresh() {
        controllers = GCController.controllers().filter { $0.extendedGamepad != nil }
        haptics = haptics.filter { id, _ in controllers.contains { ObjectIdentifier($0) == id } }
        for c in controllers {
            c.extendedGamepad?.valueChangedHandler = { _, _ in MainActor.assumeIsolated { InputCenter.shared.update() } }
        }
        update()
    }

    func key(_ code: UInt16, down: Bool) -> Bool {
        guard AppSettings.shared.keyMap[code] != nil else { return false }
        if down { keys.insert(code) } else { keys.remove(code) }
        update()
        return true
    }
    func releaseKeys() { keys.removeAll(); update() }

    func update() {
        let s = AppSettings.shared
        for port in 0..<2 {
            var p = PadState(kind: s.padKinds[port])
            if port == 0 {
                for k in keys {
                    guard let a = s.keyMap[k] else { continue }
                    if let b = a.button { p.buttons.insert(b) } else if let (i, v) = a.axis { p.sticks[i] = v }
                }
            }
            // The first controller is player 1's, along with the keyboard.
            if controllers.indices.contains(port), let g = controllers[port].extendedGamepad { read(g, &p) }
            host?.setInput(port, p)
        }
    }

    private func read(_ g: GCExtendedGamepad, _ p: inout PadState) {
        let buttons: [(GCControllerButtonInput?, PadButtons)] = [
            (g.buttonA, .cross), (g.buttonB, .circle), (g.buttonX, .square), (g.buttonY, .triangle), (g.leftShoulder, .l1), (g.rightShoulder, .r1),
            (g.leftTrigger, .l2), (g.rightTrigger, .r2), (g.leftThumbstickButton, .l3), (g.rightThumbstickButton, .r3), (g.buttonMenu, .start),
            (g.buttonOptions, .select), (g.dpad.up, .up), (g.dpad.down, .down), (g.dpad.left, .left), (g.dpad.right, .right),
        ]
        for (b, x) in buttons where b?.isPressed == true { p.buttons.insert(x) }
        let axis = { (v: Float) in UInt8(clamping: Int((v + 1) * 127.5 + 0.5)) }
        let l = g.leftThumbstick, r = g.rightThumbstick
        for (i, v) in [r.xAxis.value, -r.yAxis.value, l.xAxis.value, -l.yAxis.value].enumerated() where abs(v) > 0.08 { p.sticks[i] = axis(v) }
        // A game that only knows the D-pad can still be played with the stick.
        if p.kind == .digital {
            if l.xAxis.value < -0.5 { p.buttons.insert(.left) }
            if l.xAxis.value > 0.5 { p.buttons.insert(.right) }
            if l.yAxis.value > 0.5 { p.buttons.insert(.up) }
            if l.yAxis.value < -0.5 { p.buttons.insert(.down) }
        }
    }

    /// The pads' motors, as strong as the game asks (0 to 1).
    func rumble(port: Int, small: Bool, large: Float) {
        guard controllers.indices.contains(port) else { return }
        let c = controllers[port], id = ObjectIdentifier(c), strength = max(small ? 0.45 : 0, large)
        if haptics[id] == nil, strength > 0, let e = c.haptics?.createEngine(withLocality: .default) {
            let event = CHHapticEvent(eventType: .hapticContinuous, parameters: [.init(parameterID: .hapticIntensity, value: 1), .init(parameterID: .hapticSharpness, value: 0.3)], relativeTime: 0, duration: 30)
            if (try? e.start()) != nil, let p = try? CHHapticPattern(events: [event], parameters: []), let player = try? e.makePlayer(with: p) { haptics[id] = (e, player) }
        }
        guard let (_, player) = haptics[id] else { return }
        if strength > 0 {
            try? player.start(atTime: 0)
            try? player.sendParameters([.init(parameterID: .hapticIntensityControl, value: strength, relativeTime: 0)], atTime: 0)
        } else {
            try? player.stop(atTime: 0)
        }
    }
}
