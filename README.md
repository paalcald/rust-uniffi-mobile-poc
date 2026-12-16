# Rust Audio Processing PoC for Mobile

A small Rust audio-processing library (`audio_core`) shared by Android and iOS
through [UniFFI](https://mozilla.github.io/uniffi-rs/). It loads one WAV
track, trims it, applies a high-pass filter and a noise gate, and renders a
16- or 24-bit WAV for preview and export. Playback stays in the native app.

**Prove the boundary first, then prove the processing.**

## Status

| Milestone | Android | iOS |
|---|---|---|
| 0 — Workspace and toolchain | ✅ | ✅ (Rust side) |
| 1 — UniFFI vertical slice | ✅ | ⏳ Swift bindings generate; app needs a Mac |
| 2 — WAV load and metadata | ✅ | ⏳ |
| 3 — Trim and export | ✅ | ⏳ |
| 4 — Filters | ✅ | ⏳ |
| 5 — Preview and demo workflow | ✅ verified on emulator | ⏳ |
| 6 — Measurement and docs | ✅ desktop + emulator ([benchmarks](docs/benchmarks.md)) | ⏳ needs device runs |

Tests: 80 Rust, 19 Android JVM unit tests, 15 Android instrumented tests
(including end-to-end UI workflows), all run through Gradle's standard
`check` / `connectedCheck` (see [Testing](#testing)). The iOS side has `scripts/build-ios.sh` ready but
not yet run (see [iOS](#ios-next-steps)).

## Public API (the whole UniFFI surface)

```text
coreVersion() -> String

AudioTrack.load(path) -> AudioTrack            throws AudioError
  .info() -> TrackInfo                         { durationMs, sampleRateHz, channels, frameCount,
                                                 bitsPerSample, isFloat }
  .setTrim(startMs, endMs)                     throws InvalidTrimRange
  .clearTrim()
  .setHighPass(HighPassSettings?)              { cutoffHz }       throws InvalidFilterSettings
  .setNoiseGate(NoiseGateSettings?)            { thresholdDb }    throws InvalidFilterSettings
  .renderToFile(outputPath, OutputFormat)       → RenderInfo { outputPath, durationMs, sampleRateHz,
                                                 channels, frameCount, bitsPerSample, clippedSamples }

OutputFormat: MatchSource | Pcm16 | Pcm24

AudioError: FileNotFound | UnsupportedFormat | InvalidAudioData | DurationLimitExceeded |
            UnsupportedChannelCount | InvalidTrimRange | InvalidFilterSettings |
            OutputWriteFailed            (each carries a human-readable `detail`)
```

Only paths, settings, metadata and results cross the boundary. Samples never
do. Everything else (buffers, WAV I/O, DSP, rendering) is ordinary Rust with
no UniFFI annotations.

## Layout

```text
crates/audio_core/        Rust library: the only place audio logic lives
  src/api.rs              UniFFI facade: the only exported module
  src/error.rs            AudioError, the stable public error contract
  src/limits.rs           Guardrails: 60 s, 8–192 kHz, 64 MiB, filter ranges, max input file
  src/units.rs            Newtypes: Millis, Frames, SampleRate, Channels (+ the only ms↔frame math)
  src/audio/buffer.rs     Interleaved f32 buffer
  src/audio/wav.rs        Decoder + streaming 16/24-bit writer (atomic temp+rename)
  src/edit/settings.rs    Edit description; validated TrimRange
  src/dsp/high_pass.rs    RBJ Butterworth biquad (f64 state)
  src/dsp/noise_gate.rs   Linked-stereo gate (hold, attack/release, floor)
  src/render.rs           The single render path for preview and export
  tests/                  Integration tests through the public API (generated signals),
                          incl. workflow.rs: the complete edit→preview→export flow
  examples/bench.rs       Benchmark (desktop or Android via adb)
  uniffi.toml             Kotlin package / Swift module names
crates/uniffi-bindgen/    Bindgen CLI pinned to the same UniFFI version
scripts/build-ios.sh      iOS libraries + Swift bindings (macOS; not yet run)
apps/android/             Kotlin/Compose demo app
  build-logic/                  Gradle plugin `org.example.rust-uniffi`: Cargo + UniFFI as typed tasks
  app/src/main/…/UiModel.kt     Screen state machine (sealed types + pure transitions), JVM-tested
  app/src/main/…/FormInput.kt   Pure UI logic (parsing/formatting), JVM-tested
  app/src/main/…/WorkFiles.kt   The app's working files (not in cacheDir, see below)
  app/src/test/                 JVM unit tests
  app/src/androidTest/          On-device tests: bindings + UI workflows
docs/benchmarks.md        Measurements
```

## Prerequisites (Android)

- Rust (stable, via rustup) with the Android targets:
  `rustup target add aarch64-linux-android x86_64-linux-android`
- Android SDK with platform `android-37.2` (`sdkmanager "platforms;android-37.2"`)
- The Android NDK named by `ndkVersion` in `app/build.gradle.kts`
  (`29.0.14033849`; `sdkmanager "ndk;29.0.14033849"`). Gradle uses it both to
  link the Rust library and to strip it. No `cargo-ndk` or `ANDROID_NDK_HOME`
  is needed.
- Any Java 17+ runtime to start Gradle. Gradle downloads the JDK 21 compiler
  toolchain automatically (foojay resolver), so a JRE-only install is fine.

## Build and run

```sh
cargo test                                       # desktop tests, no mobile tooling needed
cargo run --release -p audio_core --example bench

cd apps/android && ./gradlew installDebug        # Rust libs + Kotlin bindings + APK in one step
```

The Android build drives everything, Rust included (see [How the Android build
handles Rust](#how-the-android-build-handles-rust)). Opening `apps/android` in
Android Studio and pressing Run works, even when the IDE was started without
your shell environment. The ABIs are set once, in `rustUniffi { abis = … }`.

### Demo workflow

1. **Choose WAV file**: the document picker returns a `content://` URI. The
   app copies it into app-private storage, gives Rust the plain path, and
   deletes the copy once Rust has loaded it.
2. Duration, frame count, sample rate and channel layout are shown.
3. Set the trim start/end in seconds, enable the high-pass filter and/or the
   noise gate, and choose the output format: *Match source* (shows the bit
   depth it resolves to), 16-bit or 24-bit.
4. **Render preview** renders to the app's preview file and shows the
   render time. **Play preview** plays it with `MediaPlayer`. Changing any
   setting invalidates the preview.
5. **Export WAV** renders through the same path, then opens a save dialog. The
   exported file is byte-identical to the preview for the same settings.

## How the Android build handles Rust

A small Gradle plugin in `apps/android/build-logic/` (`org.example.rust-uniffi`)
makes Cargo and UniFFI part of the normal Android build. It uses only AGP's
public Variant API, with no scripts, `Exec` hooks or `preBuild` dependencies.
For each variant it registers two typed tasks:

| Task | Does | Registered with AGP as |
|---|---|---|
| `cargoBuild<Variant>` | `cargo build -p audio_core --target <triple>` for each ABI, linking with clang from AGP's NDK at the variant's `minSdk`. Debuggable variants use the `android-dev` Cargo profile (optimized, with debug assertions and overflow checks); the others use `release`. | generated **jniLibs** (`variant.sources.jniLibs`) |
| `uniffiBindings<Variant>` | UniFFI's official Kotlin generator (the workspace's `uniffi-bindgen` crate) in library mode, reading the API from the built library | generated **Kotlin** sources (`variant.sources.kotlin`) |
| `rustTest` | `cargo test --workspace --locked`, a dependency of `check` | verification task |

Because the outputs are registered with `addGeneratedSourceDirectory`, AGP
wires the task order itself, and the files land in `app/build/generated/`.
Every task declares the Rust sources and manifests as inputs, so it is up to
date until Rust changes. A no-op build takes about 0.5 s. A Rust change
rebuilds the library and bindings, and Kotlin recompiles only if the
generated API changed. The plugin also sets `ndk.abiFilters` from
`rustUniffi.abis`, so the APK never contains an ABI without the library. It
also turns on lint's `checkGeneratedSources`: lint skips generated code by
default, and these bindings are where it found the unguarded API-28 call.

**Why not an existing plugin?** As of December 2026, Gobley, the active
Rust/UniFFI Gradle plugin, targets UniFFI 0.29 and AGP 8 and replaces
UniFFI's Kotlin generator with its own fork. Mozilla's rust-android-gradle
only builds Cargo, with no binding generation. UniFFI's own docs suggest
hand-written Gradle tasks. The plugin here does that properly: about 200
lines of typed tasks.

The release profile uses `strip = "debuginfo"`, because full stripping removes
the `UNIFFI_META_*` symbols that bindgen reads. AGP strips the APK copies.
The Kotlin bindings call native code through **JNA** (no handwritten JNI).

## Behaviour contract

| Topic | Rule |
|---|---|
| Input | PCM int 8/16/24/32-bit or float 32-bit WAV (incl. WAVE_FORMAT_EXTENSIBLE), mono/stereo, 8–192 kHz, ≤ 60 s, ≤ 64 MiB decoded. Validated from the header before allocating. Files shorter than 1 ms (the API's resolution), truncated data and non-finite float samples → `InvalidAudioData`. Samples must be tightly packed: 24-bit samples in 4-byte containers are rejected as `UnsupportedFormat`, because hound 3.5 would misread them. |
| Samples | Interleaved `f32`. Integers are scaled by `1/2^(bits-1)` (full-scale negative = -1.0). |
| Time | `durationMs` is rounded **down**. Trim frames = `floor(ms × rate / 1000)` with an exclusive end; `endMs == durationMs` means "through the last frame". At least one frame is required. |
| Order | Fixed: **trim → high-pass → noise gate → export**. Filter state starts at zero at the trim start, so earlier audio never leaks in. |
| High-pass | 2nd-order Butterworth (RBJ cookbook, Q = 1/√2), 12 dB/oct, `f64` state per channel. Cutoff from 20 Hz to the lower of 20 kHz and 0.45 × rate. |
| Noise gate | Threshold -96…0 dBFS. Linked-stereo peak detector (10 ms decay), 50 ms hold, 1 ms attack, 100 ms release, -60 dB floor; starts closed. A gate cannot tell noise from quiet wanted audio: it attenuates whatever is quiet. |
| Output | PCM WAV at 16 or 24 bits, chosen per render: `MatchSource` gives 8/16-bit int → 16-bit and 24/32-bit int or float → 24-bit. Conversion is `round(x × 2^(bits-1))` saturated, with no dither, so input at the same depth round-trips bit-exactly, and 16 → 24-bit widening is exact. Out-of-range samples are clamped and counted in `clippedSamples`. |
| Files | Written to a temp sibling, then fsynced and renamed, so no half-written files are left. The source is never written. Any output path that resolves to the source file (symlink, hard link, `..`, case variant) is refused. On Android, working files live in `noBackupFilesDir`: Android purges `cacheDir` under storage pressure, which once deleted a preview between rendering and playing it. The staged input is deleted right after load, and copying stops at `maxInputFileBytes()`. |
| Export (Android) | Render and validate first, then open the save dialog, then copy. Invalid settings never create a document. A cancelled, failed or orphaned dialog result cleans up its document and temp file. |
| Memory | Source decoded once (≈ 22 MiB for 60 s of 48 kHz stereo). Renders stream in 4,096-frame chunks (32 KiB). Decode allocation is fallible, so running out of memory gives an error, not an abort. |
| Threading | Calls are synchronous; call them off the UI thread. Settings are mutex-guarded, and a render uses a snapshot taken at its start. The Android app runs every call on one serial dispatcher. |

## Design: making wrong states unrepresentable

**Rust (internal).**
- **Newtypes** for values that are easy to mix up. `Millis`, `Frames`, `SampleRate` and `Channels` are distinct types, and the only ms↔frame conversions are `SampleRate` methods.
- **Parse, don't validate.** `Cutoff`, `Threshold` and `TrimRange` can only be built by checking constructors. `Cutoff` also carries the sample rate it was checked against. So the DSP and the renderer take proofs of validity instead of raw `f32`s plus "must be validated" comments.
- **Typestate.** The decoder only accepts a `Header` produced by validation. `PcmWriter` is consumed by `finish()`, and a drop guard deletes its temp file on every other path.

**At the UniFFI boundary,** only what UniFFI generates for *every* language from the Rust definitions: records (`HighPassSettings`, `NoiseGateSettings`, `TrackInfo`, …), the `OutputFormat` enum, and shared constants exposed as functions (`maxInputFileBytes()`). No per-language type mappings. Typestate deliberately stays inside Rust: UniFFI objects are shared, reference-counted handles, and Kotlin/Swift have no move semantics, so a "consumed" state could still be called from the foreign side.

**Android.** The screen is a sealed-type state machine (`UiModel.kt`): `NoTrack | Editing(form, preview: None | Ready | Playing)`, plus one `Operation` (`Idle | Running | ExportReady | ExportDialogOpen`). States like "playing without a preview" or two operations at once can't be represented. The transitions are pure functions with JVM unit tests, and the ViewModel only performs side effects.

## Decisions (plan §15)

| # | Decision | Choice |
|---|---|---|
| 1 | UniFFI version / workflow | **0.33.0**, pinned with `=`. Proc-macros (no UDL), library-mode bindgen through the workspace `uniffi-bindgen` crate. |
| 2 | WAV input | See the behaviour contract above |
| 3 | Channel layout | Interleaved `f32` |
| 4 | Filters | RBJ Butterworth HPF; linked-stereo envelope gate with fixed timing |
| 5 | Concurrency | Mutex-guarded settings, snapshot per render; apps serialize calls |
| 6 | File ownership | Apps stage picked documents into app-private storage and pass plain paths |
| 7 | Output format | Selectable 16/24-bit PCM WAV (default: match source), no dither |

## Testing

| Suite | Where | Runs on | What it covers |
|---|---|---|---|
| Rust unit | `crates/audio_core/src/**` (`#[cfg(test)]`) | desktop | Buffer, WAV decode/encode (8/16/24/32-bit, float, 16/24-bit writer), trim math, Butterworth response at 4 rates, gate timing, chunking invariance |
| Rust integration | `crates/audio_core/tests/*.rs` | desktop | Public API: load contract, trims, filters, output formats, source protection, plus `workflow.rs`, the complete load → edit → preview → re-edit → export flow with signal checks |
| Android JVM unit | `apps/android/app/src/test` | desktop JVM | State-machine transitions (`UiModel`), bounded staging copy, `FormInput` parsing/formatting/error messages |
| Android bindings | `app/src/androidTest/…/AudioCoreBindingsTest.kt` | device/emulator | The real `.so` through the generated Kotlin: every error subclass, metadata, 24-bit bit-exact round trip, format resolution, concurrent renders, closed handles |
| Android UI workflow | `app/src/androidTest/…/WorkflowUiTest.kt` | device/emulator | The real screen end to end: pick → configure → preview → play → export (system pickers stubbed with Espresso-Intents). Also stale-preview handling, format choice, invalid input, unsupported files, export validation before the save dialog, cancelled dialogs, orphaned dialog results |

Gradle is the single entry point and uses the standard lifecycle tasks.
The Rust workspace is registered as a component whose tests run through
cargo:

```sh
cd apps/android
./gradlew check            # no device: Rust tests (cargo) + JVM unit tests + Android lint
./gradlew connectedCheck   # device/emulator: bindings + UI workflow tests
./gradlew rustTest         # just the Rust tests
cargo test                 # the same Rust tests, without Gradle
```

- `rustTest` (from the `rust-uniffi` plugin, `verification` group) runs `cargo test --workspace
  --locked`, and `check` depends on it. Its inputs are the Rust sources and
  manifests, so Gradle skips it as up to date when nothing in Rust changed,
  and a failing Rust test fails the build. cargo's per-test results appear in
  the console. They are not merged into Gradle's HTML test report, because
  cargo has no JUnit output on stable Rust.
- Lint is part of `check`. `app/lint.xml` ignores only UniFFI's runtime-guarded
  use of `java.lang.ref.Cleaner`. Any other API-level problem in the generated
  bindings still fails the build. That is how the unguarded
  `reachabilityFence` call was found, and why `minSdk` is 28.
- In Android Studio, the same tasks show up in the Gradle tool window under
  *verification*.

## iOS next steps

On a Mac with Xcode:

1. `scripts/build-ios.sh`. It builds `aarch64-apple-ios`,
   `aarch64-apple-ios-sim` and `x86_64-apple-ios`, generates the Swift
   bindings and creates `bindings/ios/AudioCore.xcframework`. **The script has
   not been run yet.** It was written on Linux, where only the Swift-binding
   generation step could be verified (it produces `AudioCore.swift`,
   `AudioCoreFFI.h` and the modulemap). Expect small fixes on first use.
2. Create a SwiftUI app in `apps/ios/`. Add the XCFramework and
   `bindings/ios/Sources/AudioCore.swift` to the target.
3. Mirror the Android screen: `UIDocumentPickerViewController` /
   `.fileImporter` with security-scoped access to copy into the cache,
   `AVAudioPlayer` for the preview, `.fileExporter` to export. Call the Rust
   API from a background `Task`.

## Known limitations

- iOS app not built yet (see above).
- Performance figures are desktop and emulator only; physical-device runs
  are still needed ([benchmarks](docs/benchmarks.md)).
- WAV only. No resampling, no dither (24 → 16-bit truncates to the nearest
  step), and no 32-bit float export.
- Gate timing is fixed. Only the threshold is configurable.
- 60 s / 64 MiB guardrails (in `limits.rs`) bound the in-memory design.
  Longer audio would need chunked decoding.
- The Android export copies the rendered file into the chosen document. It
  does not stream into the `content://` URI.

## Android toolchain versions

AGP 9.5.3 (built-in Kotlin) · Kotlin Compose plugin 2.5.0 · Gradle 9.9.4 ·
compileSdk 37.2 / targetSdk 36 / minSdk 28 (UniFFI bindings need API 28) · Compose BOM 2026.12.00 ·
lifecycle 2.11.1 · JNA 5.19.1 · ABIs arm64-v8a + x86_64.

## Non-goals

No DAW/multitrack, recording, real-time engine, custom playback backend,
handwritten JNI/C ABI, effect graph, undo/redo, codecs beyond WAV, or ML
denoising.
