# One Rust core, native mobile apps: a UniFFI proof of concept

This repository shows how to write performance-sensitive logic **once in
Rust** and call it from **Android (Kotlin)** and **iOS (Swift)** through
bindings that [UniFFI](https://mozilla.github.io/uniffi-rs/) generates. You
write no JNI, no C headers and no hand-maintained glue.

The example is a small audio editor core. It loads a WAV file, trims it,
applies a high-pass filter and a noise gate, and renders a 16- or 24-bit WAV
for preview and export. The audio domain is incidental. What matters is the
shape: **real native work behind a small, typed API that each platform uses
as if it were its own library.**

| | Status |
|---|---|
| Rust core (decode, trim, filters, render) | ✅ 80 tests |
| Android app, through generated Kotlin | ✅ complete; 19 JVM tests + 15 on-device tests, incl. end-to-end UI workflows |
| Android build integration | ✅ Rust and bindings built by Gradle itself (no scripts) |
| iOS | 🟡 Rust side and Swift bindings generate; the SwiftUI app still needs a Mac ([next steps](#ios-next-steps)) |

---

## Why Rust + UniFFI for multiplatform

- **One implementation of the hard part.** The DSP, file format handling and
  validation live in one Rust crate, tested once on a desktop, with no
  Kotlin and Swift copies drifting apart.
- **Native apps stay native.** Each platform keeps its own UI, file pickers
  and audio playback. Only the shared logic moves to Rust. This is not a
  cross-platform UI framework.
- **The binding layer is generated, not written.** UniFFI reads the Rust API
  and emits idiomatic Kotlin and Swift: classes, data types, enums, and errors
  as exceptions. Add a field in Rust, rebuild, and both platforms see it.
- **Rust's guarantees come along.** The shared core is memory-safe. Errors
  cross the boundary as typed values, and even an unexpected Rust panic
  arrives as a catchable exception instead of a crash.

## The whole cross-language API

This is the complete surface the apps see. Everything else is internal Rust.

```rust
#[uniffi::export]
pub fn core_version() -> String;

#[derive(uniffi::Object)]
pub struct AudioTrack { /* decoded audio + edit settings, owned by Rust */ }

#[uniffi::export]
impl AudioTrack {
    #[uniffi::constructor]
    pub fn load(path: String) -> Result<Arc<Self>, AudioError>;
    pub fn info(&self) -> TrackInfo;
    pub fn set_trim(&self, start_ms: u64, end_ms: u64) -> Result<(), AudioError>;
    pub fn set_high_pass(&self, settings: Option<HighPassSettings>) -> Result<(), AudioError>;
    pub fn set_noise_gate(&self, settings: Option<NoiseGateSettings>) -> Result<(), AudioError>;
    pub fn render_to_file(&self, output_path: String, format: OutputFormat)
        -> Result<RenderInfo, AudioError>;
}

#[derive(uniffi::Record)] pub struct HighPassSettings { pub cutoff_hz: f32 }
#[derive(uniffi::Enum)]   pub enum OutputFormat { MatchSource, Pcm16, Pcm24 }
#[derive(uniffi::Error)]  pub enum AudioError { FileNotFound { detail: String }, InvalidTrimRange { detail: String }, /* … */ }
```

UniFFI turns that into this **Kotlin**, generated and used by the Android app:

```kotlin
val track = AudioTrack.load(path)                 // throws AudioException.UnsupportedFormat, …
track.setTrim(startMs = 500uL, endMs = 3_500uL)
track.setHighPass(HighPassSettings(cutoffHz = 100f))
val result = track.renderToFile(outputPath, OutputFormat.MATCH_SOURCE)
```

and into this **Swift**. The signatures below are generated; the iOS app
isn't built yet:

```swift
let track = try AudioTrack.load(path: path)       // throws AudioError.UnsupportedFormat, …
try track.setTrim(startMs: 500, endMs: 3_500)
try track.setHighPass(settings: HighPassSettings(cutoffHz: 100))
let result = try track.renderToFile(outputPath: outputPath, format: .matchSource)
```

Only paths, settings, metadata and results cross the boundary. Audio samples
never do: they stay in Rust memory from decode to export.

## Architecture

```mermaid
flowchart TB
    subgraph Android["Android app (Kotlin, Compose)"]
        A1[File picker · MediaPlayer · UI state machine]
    end
    subgraph iOS["iOS app (Swift), pending"]
        I1[Document picker · AVAudioPlayer · SwiftUI]
    end
    A1 -->|generated Kotlin + JNA| API
    I1 -->|generated Swift + C header| API
    subgraph Rust["audio_core (Rust)"]
        API["api.rs: the only UniFFI-exported module"]
        API --> Core["WAV decode/encode · trim · high-pass · noise gate · render"]
    end
```

The rule that keeps this manageable is that **UniFFI belongs at the edge.**
Only `api.rs` carries UniFFI attributes. Buffers, filters and parsers are
ordinary Rust, testable with plain `cargo test`, with no mobile tooling.

## How the Android build handles Rust

The Android build compiles the Rust and generates the bindings itself, through
a small typed Gradle plugin in
[`apps/android/build-logic`](apps/android/build-logic) that uses only AGP's
public Variant API. The app module declares:

```kotlin
plugins { id("org.example.rust-uniffi") }

rustUniffi {
    cargoWorkspace = rootProject.layout.projectDirectory.dir("../..")
    crate = "audio_core"
    bindgenCrate = "uniffi-bindgen"
    abis = listOf("arm64-v8a", "x86_64")
    debugProfile = "android-dev"
}
```

For each build variant this registers:

- **`cargoBuild<Variant>`** runs `cargo build` per ABI, linked with the NDK
  that AGP already manages, at the app's `minSdk`. AGP receives the output as
  a generated jniLibs source, packages it and strips it.
- **`uniffiBindings<Variant>`** runs UniFFI's official Kotlin generator on the
  built library. The output is registered as generated Kotlin source.
- **`rustTest`** runs `cargo test`, and `./gradlew check` depends on it.

Because the outputs are registered with AGP rather than hooked onto
`preBuild`, Gradle orders the tasks, caches them, and skips them when no
Rust changed. A no-op build takes about half a second. Pressing Run in
Android Studio just works. You don't need `cargo-ndk` or any environment
variables, and the ABI list is declared once.

**Why not an existing plugin?** As of December 2026,
[Gobley](https://github.com/gobley/gobley) targets UniFFI 0.29 / AGP 8 and
ships its own fork of the Kotlin generator.
[rust-android-gradle](https://github.com/mozilla/rust-android-gradle) builds
Cargo but doesn't generate bindings. UniFFI's own docs recommend
[hand-written Gradle tasks](https://mozilla.github.io/uniffi-rs/next/kotlin/gradle.html).
The plugin here is that recommendation done properly, in about 360 lines of
typed tasks.

## Lessons learned

These are the things that cost time, or would have shipped as bugs, in a
first Rust-on-mobile project:

1. **Don't fully strip the Rust library.** UniFFI's library-mode generator
   reads the API from `UNIFFI_META_*` symbols. `strip = true` deletes them,
   and generation fails with "No UniFFI metadata". Use
   `strip = "debuginfo"` and let AGP strip the APK copy.
2. **The Kotlin bindings use JNA, and JNA ships extra ABIs.** Without
   `abiFilters`, the APK installs on devices where your `.so` doesn't exist.
   The plugin derives the filters from the ABI list, so the two can't drift.
3. **Lint the generated code.** The UniFFI 0.33 Kotlin output calls an
   API-28 method without a version check. Lint caught it, which is why
   `minSdk` is 28. But lint *skips generated sources by default*: moving the
   bindings into `build/generated/` silently turned that check off until
   `checkGeneratedSources` was enabled.
4. **Typestate stays inside Rust.** UniFFI objects are shared,
   reference-counted handles, and Kotlin and Swift have no move semantics, so
   a "consumed" state can't be enforced across the boundary. The boundary uses
   what UniFFI generates for *every* language from Rust alone: records, enums,
   errors and exported constants. Inside Rust, newtypes (`Millis` vs
   `Frames`) and checking constructors ("parse, don't validate") make
   invalid states unrepresentable.
5. **Android purges `cacheDir` whenever storage runs low.** A flaky UI test
   showed a preview deleted between rendering and playing. Files the app
   still needs belong in `noBackupFilesDir`.
6. **Check your codec crate against odd but legal files.** `hound` decodes
   24-bit samples stored in 4-byte containers incorrectly. The core now
   rejects that layout with a clear error instead of producing noise.
7. **The API is synchronous, so call it off the main thread.** The Android app
   runs every Rust call on one serial background dispatcher, and the Rust side
   guards its state with a mutex.

## Results

On a desktop (i7-1260P), a 60 s stereo 48 kHz track **loads in ~49 ms**, and
**trim + high-pass + gate + 16-bit export takes ~46 ms**. That is about
1,250× real time, including writing and syncing the file. Peak extra memory
during a render is one 32 KiB chunk. On the Android emulator the 4 s demo
file renders in under 25 ms. Emulator numbers reflect the host CPU, not a
phone: see [docs/benchmarks.md](docs/benchmarks.md) for the full tables and
caveats. Physical-device runs are still to do.

## Testing

| Suite | Runs on | Covers |
|---|---|---|
| Rust unit + integration (80) | desktop | Decoding of every supported format, bit-exact trims at five rates, the Butterworth response at four rates, gate timing, 16/24-bit output, and a full load → edit → preview → export workflow |
| Android JVM unit (19) | desktop | The screen's state machine, input parsing, bounded file staging |
| Android on-device (15) | emulator/device | The real native library through the generated Kotlin: every error type, a 24-bit bit-exact round trip, concurrent calls. Also the real UI end to end: pick → edit → preview → play → export |

```sh
cd apps/android
./gradlew check            # Rust tests + JVM tests + lint
./gradlew connectedCheck   # on-device tests (start an emulator first)
```

## Try it

Prerequisites: Rust via rustup (`rustup target add aarch64-linux-android
x86_64-linux-android`), the Android SDK with platform `android-37.2`, and NDK
`29.0.14033849` (`sdkmanager "platforms;android-37.2" "ndk;29.0.14033849"`).
Any Java 17+ runtime can start Gradle, which downloads its own JDK 21.

```sh
cargo test                                   # the Rust core alone, no mobile tooling
cd apps/android && ./gradlew installDebug    # Rust + bindings + app, onto a device/emulator
```

Then pick any WAV file (≤ 60 s, mono or stereo), set a trim, enable the
filters, and render, play or export.

## iOS next steps

On a Mac, `scripts/build-ios.sh` builds the device and simulator libraries,
generates the Swift bindings and packages an XCFramework. It was written on
Linux, where only the Swift generation step could be verified. The SwiftUI
app then mirrors the Android one: `.fileImporter` (with security-scoped
access), `AVAudioPlayer` for the preview, and `.fileExporter`, calling the
same Rust API from a background `Task`.

## Repository layout

```text
crates/audio_core/        The Rust core. src/api.rs is the only UniFFI-exported module
crates/uniffi-bindgen/    The binding generator, pinned to the same UniFFI version
apps/android/             Kotlin/Compose app
  build-logic/            Gradle plugin: Cargo + UniFFI as typed AGP tasks
scripts/build-ios.sh      iOS libraries + Swift bindings (macOS)
docs/reference.md         Behaviour contract, design decisions, test inventory, versions
docs/benchmarks.md        Measurements and how to reproduce them
```

Versions: UniFFI 0.33.0 (pinned) · Rust stable · AGP 9.5 · Gradle 9.9 ·
Kotlin/Compose 2.5 · minSdk 28.

**Out of scope on purpose:** a DAW or multitrack editor, recording, real-time
audio, codecs beyond WAV, and any cross-platform UI layer. The point is the
boundary, not the editor.
