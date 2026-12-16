#!/usr/bin/env bash
# Builds audio_core for Android and generates its Kotlin bindings.
#
# Outputs (git-ignored and never edited by hand):
#   bindings/android/jniLibs/<abi>/libaudio_core.so
#   bindings/android/kotlin/org/example/audiocore/audio_core.kt
#
# Usage: scripts/build-android.sh [--debug]   (default: release)
# ABIs:  override with ANDROID_ABIS="arm64-v8a armeabi-v7a x86_64"
#
# NDK lookup: $ANDROID_NDK_HOME, else the newest NDK under $ANDROID_HOME/ndk
# or under sdk.dir from apps/android/local.properties. The Gradle build sets
# ANDROID_NDK_HOME to the NDK pinned by `ndkVersion`.
set -euo pipefail

ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OUT="$ROOT/bindings/android"
ABIS="${ANDROID_ABIS:-arm64-v8a x86_64}"
MIN_API=28  # keep in sync with minSdk in apps/android/app/build.gradle.kts

PROFILE_FLAG="--release"; PROFILE_DIR="release"
if [[ "${1:-}" == "--debug" ]]; then PROFILE_FLAG=""; PROFILE_DIR="debug"; fi

die() { echo "build-android.sh: $*" >&2; exit 1; }

# IDEs launched from a desktop entry don't source shell rc files, so rustup's
# PATH entry is often missing under Android Studio.
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"
command -v cargo >/dev/null || die "cargo not found (install Rust via rustup)"
command -v cargo-ndk >/dev/null || die "cargo-ndk not found (cargo install cargo-ndk)"

if [[ -z "${ANDROID_NDK_HOME:-}" ]]; then
    sdk="${ANDROID_HOME:-${ANDROID_SDK_ROOT:-}}"
    props="$ROOT/apps/android/local.properties"
    if [[ -z "$sdk" && -f "$props" ]]; then
        sdk="$(sed -n 's/^sdk\.dir=//p' "$props")"
    fi
    if [[ -n "$sdk" && -d "$sdk/ndk" ]]; then
        newest="$(ls "$sdk/ndk" | sort -V | tail -1)"
        [[ -n "$newest" ]] && export ANDROID_NDK_HOME="$sdk/ndk/$newest"
    fi
fi
[[ -n "${ANDROID_NDK_HOME:-}" && -d "$ANDROID_NDK_HOME" ]] ||
    die "no Android NDK found: set ANDROID_NDK_HOME or install one with sdkmanager \"ndk;<version>\""

cd "$ROOT"

target_args=()
for abi in $ABIS; do target_args+=(-t "$abi"); done

echo "==> Building audio_core ($PROFILE_DIR) for: $ABIS"
cargo ndk "${target_args[@]}" -P "$MIN_API" -o "$OUT/jniLibs" \
    build -p audio_core $PROFILE_FLAG

# Bindings come from the metadata embedded in the compiled library
# (UniFFI library mode). Use the *unstripped* build in target/, because the
# copies in jniLibs/ have had the metadata symbols stripped. The metadata is
# identical for every ABI, so arm64 is used.
lib="$ROOT/target/aarch64-linux-android/$PROFILE_DIR/libaudio_core.so"
[[ " $ABIS " == *" arm64-v8a "* ]] || {
    echo "==> arm64-v8a not in ANDROID_ABIS; building it for bindgen only"
    cargo ndk -t arm64-v8a -P "$MIN_API" build -p audio_core $PROFILE_FLAG
}

echo "==> Generating Kotlin bindings from $lib"
rm -rf "$OUT/kotlin"
cargo run -q -p uniffi-bindgen -- generate "$lib" \
    --language kotlin --out-dir "$OUT/kotlin" --no-format

echo "==> Done"
