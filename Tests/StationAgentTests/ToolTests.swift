import Foundation
import StationKit
import Testing
@testable import StationAgent

private let root = URL(fileURLWithPath: #filePath).deletingLastPathComponent().deletingLastPathComponent().deletingLastPathComponent()

private func tools() throws -> StationTools {
    StationTools(machine: try HeadlessMachine(bios: try Data(contentsOf: root.appendingPathComponent("resources/openbios.bin"))))
}
private func text(_ r: [String: Any]) -> String {
    (r["content"] as? [[String: Any]] ?? []).compactMap { $0["text"] as? String }.joined()
}

@Test func everyToolHasAGoodSchema() throws {
    let l = try tools().toolList
    #expect(Set(l.map { $0["name"] as! String }).count == l.count)
    #expect(JSONSerialization.isValidJSONObject(l))
    for t in l {
        let s = t["inputSchema"] as! [String: Any], p = s["properties"] as! [String: Any]
        for r in s["required"] as! [String] { #expect(p[r] != nil, "\(t["name"]!) requires \(r)") }
    }
}

@Test func debugsAProgram() throws {
    let t = try tools()
    #expect(text(t.call("run", ["seconds": 2])).contains("frame"))
    let code = "main: li t0, 0\nloop: addiu t0, t0, 1\n b loop\n nop"
    #expect(t.call("assemble", ["address": "0x80100000", "source": code, "write": true])["isError"] == nil)
    _ = t.call("add_symbol", ["name": "loop", "address": 0x8010_0004])
    _ = t.call("set_register", ["name": "pc", "value": "80100000"])
    _ = t.call("add_breakpoint", ["address": "loop", "condition": "t0 == 9"])
    #expect(text(t.call("continue", [:])).contains("Reached loop"))
    #expect(text(t.call("evaluate", ["expression": "t0"])).contains("0x00000009"))
    #expect(text(t.call("disassemble", ["count": 1])).contains("→ 80100004"))
    #expect(t.call("step_back", ["count": 3])["isError"] == nil)
    #expect(text(t.call("evaluate", ["expression": "t0"])).contains("0x00000008"))
    let shot = (t.call("screenshot", [:])["content"] as! [[String: Any]])[0]
    #expect(Data(base64Encoded: shot["data"] as! String)!.starts(with: [0x89, 0x50, 0x4E, 0x47]))
}

@Test func mistakesAreExplained() throws {
    let t = try tools()
    for (n, a) in [("nope", [:]), ("press", ["buttons": ["fire"]]), ("open", [:]), ("open", ["path": "/nowhere.cue"]), ("evaluate", ["expression": "1 +"])] as [(String, [String: Any])] {
        let r = t.call(n, a)
        #expect(r["isError"] as? Bool == true && !text(r).isEmpty, "\(n)")
    }
}
