#!/usr/bin/env bash
# Builds audio_core for iOS and generates its Swift bindings. Requires macOS + Xcode.
#
# ⚠️ NOT YET RUN: written on Linux, where only the Swift-binding generation
#    step could be verified. Expect small fixes on first use on a Mac.
#
# Outputs (git-ignored):
#   bindings/ios/AudioCore.xcframework   static lib: device + simulator (arm64 + x86_64)
#   bindings/ios/Sources/AudioCore.swift generated Swift API (add to the app target)
#
# Usage: scripts/build-ios.sh
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/bindings/ios"
DEVICE=aarch64-apple-ios
SIMS=(aarch64-apple-ios-sim x86_64-apple-ios)
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
export IPHONEOS_DEPLOYMENT_TARGET="${IPHONEOS_DEPLOYMENT_TARGET:-15.0}"

[[ "$(uname)" == Darwin ]] || { echo "build-ios.sh: needs macOS with Xcode" >&2; exit 1; }
rustup target add "$DEVICE" "${SIMS[@]}" >/dev/null

cd "$ROOT"
for t in "$DEVICE" "${SIMS[@]}"; do
    echo "==> Building audio_core for $t"
    cargo build -p audio_core --release --target "$t"
done

# Bindings come from library metadata, which is identical for every target,
# so the host build is used (UniFFI library mode).
echo "==> Generating Swift bindings"
cargo build -p audio_core --release
gen="$(mktemp -d)"
cargo run -q -p uniffi-bindgen -- generate "target/release/libaudio_core.dylib" \
    --language swift --out-dir "$gen"

rm -rf "$OUT"
mkdir -p "$OUT/Sources" "$OUT/headers" "$OUT/sim"
cp "$gen/AudioCore.swift" "$OUT/Sources/"
cp "$gen/AudioCoreFFI.h" "$OUT/headers/"
# Xcode looks for exactly "module.modulemap" inside the XCFramework headers.
cp "$gen/AudioCoreFFI.modulemap" "$OUT/headers/module.modulemap"

echo "==> Creating XCFramework"
sim_libs=()
for t in "${SIMS[@]}"; do sim_libs+=("target/$t/release/libaudio_core.a"); done
lipo -create "${sim_libs[@]}" -output "$OUT/sim/libaudio_core.a"
xcodebuild -create-xcframework \
    -library "target/$DEVICE/release/libaudio_core.a" -headers "$OUT/headers" \
    -library "$OUT/sim/libaudio_core.a" -headers "$OUT/headers" \
    -output "$OUT/AudioCore.xcframework"
rm -rf "$OUT/sim" "$OUT/headers" "$gen"

echo "==> Done: add bindings/ios/AudioCore.xcframework and Sources/AudioCore.swift to the app target"
