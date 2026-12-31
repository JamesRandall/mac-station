import StationKit
import CGtk
import CSDL3
import Foundation
import Observation

/// The keyboard and the computer's game controllers (through SDL), as the console's two pads.
@MainActor @Observable
final class InputCenter {
    static let shared = InputCenter()
    @ObservationIgnored private var keys: Set<UInt16> = []
    @ObservationIgnored private weak var host: EmulatorHost?
    @ObservationIgnored private var pads: [(id: SDL_JoystickID, pad: OpaquePointer)] = []
    /// What the controllers call themselves.
    private(set) var names: [String] = []

    private init() {
        guard SDL.controllers else { return }
        // SDL's events, looked for often enough for a controller.
        g_timeout_add(8, { _ in MainActor.assumeIsolated { InputCenter.shared.look() }; return 1 }, nil)
    }

    private func look() {
        var e = SDL_Event(), changed = false
        while SDL_PollEvent(&e) {
            switch SDL_EventType(rawValue: e.type) {
            case SDL_EVENT_GAMEPAD_ADDED:
                if let p = SDL_OpenGamepad(e.gdevice.which) { pads.append((e.gdevice.which, p)) }
                refresh()
            case SDL_EVENT_GAMEPAD_REMOVED:
                if let i = pads.firstIndex(where: { $0.id == e.gdevice.which }) { SDL_CloseGamepad(pads.remove(at: i).pad) }
                refresh()
            case SDL_EVENT_GAMEPAD_AXIS_MOTION, SDL_EVENT_GAMEPAD_BUTTON_DOWN, SDL_EVENT_GAMEPAD_BUTTON_UP: changed = true
            default: break
            }
        }
        if changed { update() }
    }
    private func refresh() {
        names = pads.map { SDL_GetGamepadName($0.pad).map { String(cString: $0) } ?? "Controller" }
        update()
    }

    func attach(_ h: EmulatorHost?) { host = h; update() }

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
            if pads.indices.contains(port) { read(pads[port].pad, &p) }
            host?.setInput(port, p)
        }
    }

    private func axis(_ p: OpaquePointer, _ a: SDL_GamepadAxis) -> Double { max(-1, Double(SDL_GetGamepadAxis(p, a)) / 32767) }
    private func read(_ g: OpaquePointer, _ p: inout PadState) {
        let buttons: [(SDL_GamepadButton, PadButtons)] = [
            (SDL_GAMEPAD_BUTTON_SOUTH, .cross), (SDL_GAMEPAD_BUTTON_EAST, .circle), (SDL_GAMEPAD_BUTTON_WEST, .square), (SDL_GAMEPAD_BUTTON_NORTH, .triangle),
            (SDL_GAMEPAD_BUTTON_LEFT_SHOULDER, .l1), (SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER, .r1), (SDL_GAMEPAD_BUTTON_LEFT_STICK, .l3), (SDL_GAMEPAD_BUTTON_RIGHT_STICK, .r3),
            (SDL_GAMEPAD_BUTTON_START, .start), (SDL_GAMEPAD_BUTTON_BACK, .select),
            (SDL_GAMEPAD_BUTTON_DPAD_UP, .up), (SDL_GAMEPAD_BUTTON_DPAD_DOWN, .down), (SDL_GAMEPAD_BUTTON_DPAD_LEFT, .left), (SDL_GAMEPAD_BUTTON_DPAD_RIGHT, .right),
        ]
        for (b, x) in buttons where SDL_GetGamepadButton(g, b) { p.buttons.insert(x) }
        if axis(g, SDL_GAMEPAD_AXIS_LEFT_TRIGGER) > 0.25 { p.buttons.insert(.l2) }
        if axis(g, SDL_GAMEPAD_AXIS_RIGHT_TRIGGER) > 0.25 { p.buttons.insert(.r2) }
        // (Down's more, here and there.)
        let x = axis(g, SDL_GAMEPAD_AXIS_LEFTX), y = axis(g, SDL_GAMEPAD_AXIS_LEFTY)
        for (i, v) in [axis(g, SDL_GAMEPAD_AXIS_RIGHTX), axis(g, SDL_GAMEPAD_AXIS_RIGHTY), x, y].enumerated() where abs(v) > 0.08 { p.sticks[i] = UInt8(clamping: Int((v + 1) * 127.5 + 0.5)) }
        // A game that only knows the D-pad can still be played with the stick.
        if p.kind == .digital {
            if x < -0.5 { p.buttons.insert(.left) }
            if x > 0.5 { p.buttons.insert(.right) }
            if y < -0.5 { p.buttons.insert(.up) }
            if y > 0.5 { p.buttons.insert(.down) }
        }
    }

    /// The pads' motors, as strong as the game asks (0 to 1).
    func rumble(port: Int, small: Bool, large: Float) {
        guard pads.indices.contains(port) else { return }
        // (Until it's told otherwise, or half a minute's gone by: as on the Mac.)
        SDL_RumbleGamepad(pads[port].pad, UInt16(max(0, min(1, large)) * 65535), small ? 0x7300 : 0, 30_000)
    }
}
