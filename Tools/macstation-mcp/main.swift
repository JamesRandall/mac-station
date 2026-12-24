import Foundation
import StationAgent
import StationKit

let help = """
macstation-mcp: MacStation for AI agents (MCP) and editors (DAP), over standard input and output.

  macstation-mcp --attach        Drive the console in the MacStation window (the app must be open)
  macstation-mcp                 Drive a console of its own, without a window
  macstation-mcp --bios FILE     …with this BIOS instead of OpenBIOS
  macstation-mcp --dap           Be a debug adapter, for VS Code and other editors
  macstation-mcp --dap --attach  …debugging in the MacStation window
"""

var arguments = Array(CommandLine.arguments.dropFirst())
func fail(_ s: String) -> Never { FileHandle.standardError.write(Data((s + "\n").utf8)); exit(1) }
func bios() -> Data {
    if let i = arguments.firstIndex(of: "--bios") {
        guard i + 1 < arguments.count, let d = FileManager.default.contents(atPath: arguments[i + 1]) else { fail("Can’t read the BIOS.") }
        return d
    }
    guard let u = AgentPaths.openBIOS, let d = try? Data(contentsOf: u) else { fail("Can’t find OpenBIOS: give a BIOS with --bios.") }
    return d
}

if arguments.contains("--help") || arguments.contains("-h") {
    print(help)
} else if arguments.contains("--attach"), arguments.contains("--dap") {
    do { try DAPRelay.run() } catch { fail(error.localizedDescription) }
} else if arguments.contains("--attach") {
    MCPServer(tools: AppConnection(), instructions: agentInstructions).run()
} else {
    do {
        let machine = try HeadlessMachine(bios: bios())
        if arguments.contains("--dap") {
            DAPServer(machine: machine).run()
        } else {
            MCPServer(tools: StationTools(machine: machine), instructions: agentInstructions).run()
        }
    } catch { fail(error.localizedDescription) }
}
