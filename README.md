# Rust Audio Processing PoC for Mobile

A small Rust audio-processing library (`audio_core`) shared by Android and iOS
through [UniFFI](https://mozilla.github.io/uniffi-rs/). The full plan is in
`rust_audio_mobile_poc_plan.md` (kept outside the repo).

**Prove the boundary first, then prove the processing.**

## Status

| Milestone | State |
|---|---|
| 0 — Workspace and toolchain | ✅ done |
| 1 — UniFFI vertical slice | ✅ Android · ⏳ iOS (needs a Mac) |
| 2 — WAV load and metadata | 🟡 header validation and metadata done, sample decoding next |
| 3–6 | not started |

## Layout

```text
crates/audio_core/      Rust library: the only place audio logic lives
  src/api.rs            UniFFI-exported facade (AudioTrack, TrackInfo, core_version)
  src/error.rs          AudioError, the stable public error contract
  src/limits.rs         PoC guardrails (60 s, mono/stereo, 8–192 kHz)
  src/audio/wav.rs      WAV header validation (internal, not exported)
  tests/                Desktop tests using generated signals
  uniffi.toml           Kotlin package / Swift module names
crates/uniffi-bindgen/  Bindgen CLI pinned to the same UniFFI version
scripts/                Build + binding-generation scripts
bindings/               GENERATED (git-ignored): .so files and Kotlin sources
apps/android/           Kotlin/Compose demo app
```

## Prerequisites

- Rust (stable) with Android targets:
  `rustup target add aarch64-linux-android x86_64-linux-android`
- `cargo install cargo-ndk`
- Android SDK with platform `android-37.2` (`sdkmanager "platforms;android-37.2"`)
- Android NDK r28 or newer, installed through the SDK manager. The Gradle build
  pins `ndkVersion = 29.0.14033849` and passes it to the Rust step; change it to
  match yours. Run outside Gradle, the script uses `$ANDROID_NDK_HOME`, falling
  back to the newest NDK in the SDK (found via `ANDROID_HOME` or
  `apps/android/local.properties`).
- Any Java 17+ runtime to start Gradle. Gradle downloads the JDK 21 compiler
  toolchain automatically (foojay resolver), so a JRE-only install is fine.

## Build and run

```sh
# Desktop tests (no mobile tooling needed)
cargo test

# Android: Rust libs + Kotlin bindings + APK, all in one step
cd apps/android
./gradlew installDebug           # or assembleDebug

# Rust/bindings only
scripts/build-android.sh         # release (default)
scripts/build-android.sh --debug
ANDROID_ABIS="arm64-v8a armeabi-v7a x86_64" scripts/build-android.sh
```

Gradle's `preBuild` runs `scripts/build-android.sh`, so opening
`apps/android` in Android Studio and pressing Run also works, even when the IDE
was started without your shell environment. The script adds `~/.cargo/bin`
(or `$CARGO_HOME/bin`) to `PATH` itself. Pass `-PskipRust` to skip the Rust
step when changing only Kotlin code.

## How the bindings are produced

1. `cargo ndk` builds `libaudio_core.so` for each ABI into
   `bindings/android/jniLibs/<abi>/`.
2. `uniffi-bindgen generate <lib> --language kotlin` reads the metadata
   embedded in the **unstripped** arm64 build in `target/` (library mode) and
   writes `bindings/android/kotlin/org/example/audiocore/audio_core.kt`.
3. The app module adds both folders as source sets. Generated code never sits
   next to handwritten code.

The release profile uses `strip = "debuginfo"` rather than `strip = true`,
because full stripping removes the `UNIFFI_META_*` symbols that bindgen reads.
AGP strips the copies it packages into the APK.

The Kotlin bindings call native code through **JNA** (`net.java.dev.jna:jna@aar`).
There is no handwritten JNI.

## Decisions (plan §15)

| # | Decision | Choice |
|---|---|---|
| 1 | UniFFI version / workflow | **0.33.0**, pinned with `=` in the workspace. Proc-macros (no UDL). Library-mode bindgen through the workspace `uniffi-bindgen` crate. |
| 2 | WAV input | PCM int 8/16/24/32-bit, IEEE float 32-bit, mono/stereo, 8–192 kHz, ≤ 60 s. Validated from the header before decoding. Files whose data chunk is shorter than the header declares (truncated) are rejected as `InvalidAudioData`. |
| 3 | Channel layout | Interleaved `f32` (planned for Milestone 2) |
| 4 | Filters | RBJ cookbook biquad HPF with `f64` state. Linked-stereo envelope gate (Milestone 4). |
| 5 | Concurrency | Calls are synchronous and blocking, so call them off the UI thread (`Dispatchers.IO`). One operation at a time per `AudioTrack`, enforced with a `Mutex` when settings arrive (Milestone 3). |
| 6 | File ownership | Apps copy picked documents into cache storage and pass plain paths. Rust never sees `content://` URIs. |
| 7 | Output format | 16-bit PCM WAV, clamped to [-1, 1] (Milestone 3) |

Time conventions: `duration_ms` rounds **down**, so it always maps to a frame
inside the file.

## Android toolchain versions

AGP 9.5.3 (built-in Kotlin) · Kotlin Compose plugin 2.5.0 · Gradle 9.9.4 ·
compileSdk 37.2 / targetSdk 36 / minSdk 26 · Compose BOM 2026.12.00 ·
JNA 5.19.1 · ABIs arm64-v8a + x86_64 (keep `abiFilters` in sync with
`ANDROID_ABIS`).

## Non-goals

No DAW/multitrack, recording, real-time engine, custom playback backend,
handwritten JNI/C ABI, effect graph, undo/redo, codecs beyond WAV, or ML
denoising.
