# MacStation

A PlayStation emulator for the Mac and Linux: a Rust core with a native app for each (SwiftUI and Metal, or GTK 4 and libadwaita), a Game Library, a debugger that steps backwards, and an MCP server for AI agents.

![Server Slaughter running in MacStation, with its CRT display](docs/console.jpg)

It comes with OpenBIOS, a free BIOS, so it works as it is. It doesn't come with games: use discs you own.

MacStation is a sibling of the [Acorn Playground](https://acornplayground.org) emulators, and is built the way they are:

- **[MacBeeb](https://github.com/acorn-playground/macbeeb)**: the BBC Micro
- **[MacElk](https://github.com/acorn-playground/macelk)**: the Acorn Electron
- **[MacArch](https://github.com/acorn-playground/macarch)**: the Acorn Archimedes

You can try all three in your browser at [acornplayground.org](https://acornplayground.org).

## Build and run

You need macOS 26, Xcode 26 and Rust (`rustup`, with the `aarch64-apple-darwin` target, and `x86_64-apple-darwin` for universal builds).

```sh
scripts/build-app.sh && open build/MacStation.app
DEV=1 scripts/build-app.sh      # while working on it: seconds, not a minute
```

`scripts/release.sh` makes a signed and notarised release.

### On Linux

MacStation is a GNOME app on Linux, with the same core, library, debugger and agent tools. Releases have a `.deb` for Ubuntu and Debian (26.04's libraries or later) and a `.tar.xz` with an installer for others, for Intel and Arm. To build it you need Swift 6.2, Rust, GTK 4 and libadwaita:

```sh
scripts/linux-deps.sh           # what it builds against
scripts/install-linux.sh        # builds it, and installs it in ~/.local
```

Shortcuts use Ctrl where this page has ⌘. [docs/linux.md](docs/linux.md) has the rest.

## The app

![The welcome screen](docs/welcome.jpg)

- **Welcome screen**, with ways into the console, the library and the debugger. Choose what opens first at its foot.
- **Discs**: CUE and BIN, CHD, ISO, IMG, CCD (with an `.sbi` file beside it for a protected one). **Programs**: PS-X EXE and ELF. Open one, drop it on the window, or double-click it in the Finder.
- **Game Library** (⌘L): drag in discs or whole folders. They stay where they are. Covers are yours to choose (drop a picture on a game, or keep one beside the disc with its name). The Classics shelf is a Top 25 that lights up as you add your own discs.
- **States**: Quick Save ⌘S, Quick Load ⌥⌘S, four slots, or files. Games continue where you left them.
- **Rewind** (⌘Z, or ⌥⌘Z for the timeline) over the last minute.
- **Controllers**: anything that works with your Mac, with sticks and rumble, for two players. Or the keyboard: arrows, X ✕, C ○, Z □, S △, A and D L1 and R1, Q and E L2 and R2, Return Start, Space Select. Change them in Settings.
- **Memory cards**: choose, make and look inside them, or have one for each game.
- **BIOS**: OpenBIOS, or add your own 512K file. Some games need Sony's.
- Sharp, smooth or CRT display, screenshots, movies, faster discs, full speed.

## The debugger (⌘D)

![The debugger, stopped at a vertical blank interrupt](docs/debugger.png)

Disassembly with your source lines, a memory editor, CPU and GTE registers, the call stack, the hardware, and every sound channel (click one to silence it). Breakpoints on code, reads, writes, exceptions, interrupts and BIOS calls, with conditions, counts, and messages instead of stopping. Step over F6, into F7, out F8, a frame F9, **back ⇧F7**, and run backwards to a breakpoint ⇧F5. Trace, profile, change instructions as it runs, and look through video memory (⇧⌘D) as textures and palettes.

Expressions work wherever an address does: `a0 + 4`, `[0x80010000]`, `main`.

**VS Code**: `Tools/vscode` is an extension that debugs in the app's window. Any editor with DAP can use `macstation-mcp --dap --attach`.

## AI agents (MCP)

MCP ▸ Connect an AI Agent… has the command for Claude Code or Codex. With `--attach` agents use the console in the window as you watch, and the Activity Log shows what they did; without it, `macstation-mcp` has a hidden one of its own. There are tools to play, look, search memory, set breakpoints, step, patch, trace and profile.

## Layout

| | |
|---|---|
| `core/` | The console, in Rust: CPU, GTE, GPU, SPU, MDEC, CD-ROM, DMA, timers, pads and cards; rewind, debugger, assembler, symbols. `session.rs` puts them behind named commands |
| `ffi/` | The C interface Swift uses |
| `cli/` | `macstation-cli`: runs, inspects and measures without a window |
| `Apps/StationKit` | Swift over the C interface |
| `Apps/MacStation` | The app; its Linux interface is in `Linux/` |
| `Apps/System` | The libraries it uses on Linux |
| `Tools/StationAgent`, `Tools/macstation-mcp` | MCP and DAP |

The core is deterministic: the same input gives the same machine to the cycle, which is what makes rewind and stepping backwards work.

## Tests

```sh
cargo test --profile quick                    # the core
swift test                                    # the agent tools (after scripts/build-core.sh)
Tests/programs/build.sh                       # makes build/tests/hello.elf (needs LLVM's clang)
Tests/scripts/agents.py dap build/MacStation.app/Contents/MacOS/macstation-mcp build/tests/hello.elf
Tests/scripts/agents.py mcp build/MacStation.app/Contents/MacOS/macstation-mcp DISC.cue
MACSTATION_SELFTEST=FOLDER MACSTATION_SELFTEST_DISC=DISC.cue build/MacStation.app/Contents/MacOS/MacStation
```

The last goes through the app's windows with a disc, and leaves pictures and `results.txt` in the folder. It keeps its settings and files apart from yours.

## What it doesn't do yet

- Cycle-exact timing: DMA chopping, bus waits and the timers' pause modes are approximate, and the drive's seeks aren't timed exactly.
- MDEC output can be one step out from the hardware's.
- PBP images, light guns, mice, multitaps and the link cable.

## Thanks

To Martin Korth and everyone behind [psx-spx](https://psx-spx.consoledev.net), to PCSX-Redux for OpenBIOS, and to the authors of [ps1-tests](https://github.com/JaCzekanski/ps1-tests). Licences are in `Licences/`.

MacStation is free under the GPL, version 3 or later. PlayStation is a trademark of Sony Interactive Entertainment, which has nothing to do with this.

## Licensing

This project is publicly distributed under the GNU General Public License, version 3 or later.

James Randall, as copyright holder, retains the right to distribute and license his original code under alternative terms, including incorporation into proprietary commercial products published under the Playable Things brand.

Third-party components remain subject to their respective licences. This statement does not alter the rights granted to recipients under the GNU General Public License.
