# One Rust core, native mobile apps: a UniFFI proof of concept

This repository shows how to write performance-sensitive logic **once in
Rust** and call it from **Android (Kotlin)** and **iOS (Swift)** through
bindings that [UniFFI](https://mozilla.github.io/uniffi-rs/) generates. You
write no JNI, no C headers and no hand-maintained glue.

The example is a small audio editor core. It loads a WAV file, trims it,
applies a high-pass filter and a noise gate to chosen sections, and renders a
16- or 24-bit WAV for preview and export. The audio domain is incidental. What matters is the
shape: **real native work behind a small, typed API that each platform uses
as if it were its own library.**

<p align="center">
  <img src="docs/images/landscape.png" alt="The waveform editor in landscape: Select and Cut tools, five sections tagged HP or Gate, the clip handles, the playhead, and the processed waveform drawn over the source" width="100%">
</p>
<p align="center">
  <img src="docs/images/sections.png" alt="Portrait: a selected section and its effects, while the preview plays" width="30%">
  &nbsp;
  <img src="docs/images/effects.png" alt="Portrait: high-pass and noise gate controls for one section, and the output format" width="30%">
  &nbsp;
  <img src="docs/images/dark.png" alt="The same edit in the dark theme" width="30%">
</p>
<p align="center"><sub>The Android app: every waveform, cut, effect and render goes through the Rust core.</sub></p>

> **You are on the `async-app` branch.** Here the demo app renders through
> the UniFFI async API (`renderToFileAsync`, a Kotlin `suspend fun`): renders
> and exports show a progress bar and can be cancelled, which stops the Rust
> work. On [`master`](https://github.com/paalcald/rust-uniffi-mobile-poc) the
> app uses the synchronous API. See [docs/concurrency.md](docs/concurrency.md)
> for how the shapes compare.

| | Status |
|---|---|
| Rust core (decode, trim, per-section filters, waveform, render; sync, async and event-loop APIs) | ✅ 124 tests |
| Android app, through generated Kotlin | ✅ complete: Material 3 waveform editor; renders via the async API; 34 JVM tests + 23 on-device tests, incl. end-to-end UI workflows driven by touch |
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
    pub fn set_effect_sections(&self, sections: Vec<EffectSection>) -> Result<(), AudioError>;
    pub fn waveform(&self, buckets: u32) -> Waveform;
    pub fn render_to_file(&self, output_path: String, format: OutputFormat)
        -> Result<RenderInfo, AudioError>;
}

#[derive(uniffi::Record)] pub struct EffectSection { pub start_ms: u64, pub end_ms: u64,
    pub high_pass: Option<HighPassSettings>, pub noise_gate: Option<NoiseGateSettings> }
#[derive(uniffi::Record)] pub struct HighPassSettings { pub cutoff_hz: f32 }
#[derive(uniffi::Record)] pub struct Waveform { pub mins: Vec<f32>, pub maxs: Vec<f32> }
#[derive(uniffi::Enum)]   pub enum OutputFormat { MatchSource, Pcm16, Pcm24 }
#[derive(uniffi::Error)]  pub enum AudioError { FileNotFound { detail: String }, InvalidTrimRange { detail: String }, /* … */ }
```

UniFFI turns that into this **Kotlin**, generated and used by the Android app:

```kotlin
val track = AudioTrack.load(path)                 // throws AudioException.UnsupportedFormat, …
track.setTrim(startMs = 500uL, endMs = 3_500uL)
track.setEffectSections(listOf(EffectSection(startMs = 0uL, endMs = 1_200uL, highPass = HighPassSettings(cutoffHz = 100f))))
val result = track.renderToFile(outputPath, OutputFormat.MATCH_SOURCE)
```

and into this **Swift**. The signatures below are generated; the iOS app
isn't built yet:

```swift
let track = try AudioTrack.load(path: path)       // throws AudioError.UnsupportedFormat, …
try track.setTrim(startMs: 500, endMs: 3_500)
try track.setEffectSections(sections: [EffectSection(startMs: 0, endMs: 1_200, highPass: HighPassSettings(cutoffHz: 100))])
let result = try track.renderToFile(outputPath: outputPath, format: .matchSource)
```

The render also comes in two non-blocking shapes, both generated from Rust
alone:

```rust
// UniFFI async: a Kotlin `suspend fun`, a Swift `async throws` method
pub async fn render_to_file_async(self: Arc<Self>, output_path: String, format: OutputFormat,
    listener: Option<Box<dyn RenderProgressListener>>) -> Result<RenderInfo, AudioError>;

// A Rust-owned event loop: submit jobs, cancel them, receive events through a listener
impl AudioEngine {
    pub fn new(listener: Arc<dyn RenderListener>, workers: u32) -> Result<Arc<Self>, EngineError>;
    pub fn submit_render(&self, track: Arc<AudioTrack>, output_path: String, format: OutputFormat) -> Result<JobId, EngineError>;
    pub fn cancel(&self, job: JobId) -> bool;
}
```

[docs/concurrency.md](docs/concurrency.md) compares the three shapes:
threading, cancellation, progress, platform differences, and measurements.
The demo app on this branch uses the synchronous API. The
[`async-app`](https://github.com/paalcald/rust-uniffi-mobile-poc/tree/async-app)
branch switches its renders to UniFFI async, with a progress bar and a
Cancel button that stops the Rust work.

Only paths, settings, metadata, results and a small waveform summary (one
min/max pair per pixel column) cross the boundary. Audio samples never do:
they stay in Rust memory from decode to export.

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

## Testing

| Suite | Runs on | Covers |
|---|---|---|
| Rust unit + integration (124) | desktop | Decoding of every supported format, bit-exact trims at five rates, the Butterworth response at four rates, gate timing, effects confined to their sections with click-free edges, waveform peaks, 16/24-bit output, a full load → edit → preview → export workflow, and the async and event-loop APIs (cancellation, progress, ordering, shutdown) |
| Android JVM unit (34) | desktop | The screen's state machine (cuts, sections, clip handles, stale preview, render progress), input parsing, bounded file staging |
| Android on-device (23) | emulator/device | The real native library through the generated Kotlin: every error type, a 24-bit bit-exact round trip, concurrent calls, and a contract test that every API shape (sync, async, event loop) renders identical bytes and cancels cleanly. Also the real UI end to end, driven by touch: pick → cut → effect on one section → clip → play → export, and cancelling a render |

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

Then open any WAV file (≤ 60 s, mono or stereo). The app draws its
waveform: split it with the scissors tool, tap a section to give it a
high-pass filter or a noise gate, drag the handles (or "Keep only this") to
set the clip, and press Play, which renders the preview in Rust and overlays
the processed waveform, or Export. While a render runs, a progress bar and
a Cancel button appear.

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
docs/concurrency.md       Sync vs UniFFI async vs Rust event loop: design and benchmark
docs/reference.md         Behaviour contract, design decisions, test inventory, versions
docs/benchmarks.md        Measurements and how to reproduce them
docs/images/              README screenshots
```

Versions: UniFFI 0.33.0 (pinned) · Rust stable · AGP 9.5 · Gradle 9.9 ·
Kotlin/Compose 2.5 · minSdk 28.

**Out of scope on purpose:** a DAW or multitrack editor, recording, real-time
audio, codecs beyond WAV, and any cross-platform UI layer. The point is the
boundary, not the editor.

## License

Licensed under either of

- Apache License, Version 2.0 ([LICENSE-APACHE](LICENSE-APACHE))
- MIT license ([LICENSE-MIT](LICENSE-MIT))

at your option.

Unless you explicitly state otherwise, any contribution intentionally
submitted for inclusion in this work by you, as defined in the Apache-2.0
license, shall be dual licensed as above, without any additional terms or
conditions.
