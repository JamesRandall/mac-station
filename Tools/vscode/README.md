# MacStation: PlayStation debugger

Debug PlayStation programs from VS Code, running in [MacStation](../../README.md)'s window.

Build with `-g`, and press F5 with a configuration like this in `launch.json`:

```json
{ "type": "macstation", "request": "launch", "name": "Run", "program": "${workspaceFolder}/build/game.elf" }
```

To debug a disc, make `program` the disc image and `symbols` the ELF its program came from. `"request": "attach"` joins whatever's running in the window.

There are breakpoints on lines, functions, instructions and data, with conditions, counts and log messages; stepping back and running backwards, over the last minute; registers (which you can change), memory and disassembly. What the program prints is in the Debug Console.

To install it from here: `npx @vscode/vsce package` in this folder, then *Install from VSIX…* in VS Code.
