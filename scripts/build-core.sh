#!/bin/sh
# Builds the Rust core as build/lib/libstation.a (and macstation-cli).
#   scripts/build-core.sh              this Mac's architecture
#   PROFILE=quick scripts/build-core.sh  the same, in seconds, and a little slower to run
#   UNIVERSAL=1 scripts/build-core.sh  Apple silicon and Intel
set -e
cd "$(dirname "$0")/.."
export MACOSX_DEPLOYMENT_TARGET=26.0
mkdir -p build/lib build/bin
if [ -n "$UNIVERSAL" ]; then
    for t in aarch64-apple-darwin x86_64-apple-darwin; do cargo build --release --target $t -p station-ffi -p macstation-cli; done
    lipo -create target/aarch64-apple-darwin/release/libstation.a target/x86_64-apple-darwin/release/libstation.a -output build/lib/libstation.new
    lipo -create target/aarch64-apple-darwin/release/macstation-cli target/x86_64-apple-darwin/release/macstation-cli -output build/bin/macstation-cli
else
    PROFILE=${PROFILE:-release}
    cargo build --profile "$PROFILE" -p station-ffi -p macstation-cli
    cp "target/$PROFILE/libstation.a" build/lib/libstation.new
    cp "target/$PROFILE/macstation-cli" build/bin/
fi
# SwiftPM doesn't notice when a library it links changes, so make it link again.
if cmp -s build/lib/libstation.new build/lib/libstation.a; then
    rm build/lib/libstation.new
else
    mv build/lib/libstation.new build/lib/libstation.a
    rm -f .build/out/Products/*/MacStation .build/out/Products/*/macstation-mcp
    rm -rf .build/out/Products/*/*.xctest
fi
