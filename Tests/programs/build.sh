#!/bin/sh
# Builds build/tests/hello.elf. Needs a clang that can make MIPS code, which
# Apple's can't: Swiftly's or Homebrew's LLVM (or set CLANG).
set -e
cd "$(dirname "$0")/../.."
for c in "$CLANG" "$HOME/.swiftly/bin/clang" "$HOME/.local/share/swiftly/bin/clang" /opt/homebrew/opt/llvm/bin/clang; do [ -x "$c" ] && break; done
mkdir -p build/tests
F="--target=mipsel-none-elf -march=mips1 -mabi=32 -msoft-float -mno-abicalls -fno-pic -G0 -ffreestanding -fno-builtin -g"
"$c" $F -O1 -c "$PWD/Tests/programs/hello.c" -o build/tests/hello.o
"$c" $F -c Tests/programs/start.s -o build/tests/start.o
"$(dirname "$c")/ld.lld" -Ttext=0x80010000 -e _start build/tests/start.o build/tests/hello.o -o build/tests/hello.elf
