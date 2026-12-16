#!/usr/bin/env bash
# Runs every test suite:
#   1. Rust (backend): unit + integration + workflow tests     cargo test
#   2. Android JVM unit tests (frontend logic)                 gradlew testDebugUnitTest
#   3. Android instrumented tests: bindings + UI workflow      gradlew connectedDebugAndroidTest
#      (needs a running emulator or connected device; skipped with a notice otherwise)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
export PATH="${CARGO_HOME:-$HOME/.cargo}/bin:$PATH"

echo "==> [1/3] Rust tests"
(cd "$ROOT" && cargo test --quiet)

cd "$ROOT/apps/android"
echo "==> [2/3] Android JVM unit tests"
./gradlew --quiet testDebugUnitTest

echo "==> [3/3] Android instrumented tests"
adb="${ANDROID_HOME:-$HOME/Android/Sdk}/platform-tools/adb"
if [[ -x "$adb" ]] && "$adb" get-state >/dev/null 2>&1; then
    ./gradlew --quiet connectedDebugAndroidTest -PskipRust
else
    echo "    skipped: no device/emulator connected (start one and re-run)"
fi
echo "==> All suites passed"
