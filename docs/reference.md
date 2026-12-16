# Reference

Details behind the [README](../README.md): the behaviour contract of the
Rust core, design decisions, the full test inventory and the toolchain
versions.

## Behaviour contract

| Topic | Rule |
|---|---|
| Input | PCM int 8/16/24/32-bit or float 32-bit WAV (incl. WAVE_FORMAT_EXTENSIBLE), mono/stereo, 8–192 kHz, ≤ 60 s, ≤ 64 MiB decoded. Validated from the header before allocating. Files shorter than 1 ms (the API's resolution), truncated data and non-finite float samples → `InvalidAudioData`. Samples must be tightly packed: 24-bit samples in 4-byte containers are rejected as `UnsupportedFormat`, because hound 3.5 would misread them. |
| Samples | Interleaved `f32`. Integers are scaled by `1/2^(bits-1)` (full-scale negative = -1.0). |
| Time | `durationMs` is rounded **down**. Trim frames = `floor(ms × rate / 1000)` with an exclusive end; `endMs == durationMs` means "through the last frame". At least one frame is required. |
| Order | Fixed: **trim → effect sections (each: high-pass → noise gate) → export**. Filter state starts at zero within the trim, so audio before the trim start never leaks in. |
| Effect sections | `set_effect_sections` replaces all sections at once. Each is a `[start_ms, end_ms)` range on the **source** timeline (same ms rules as the trim) with an optional high-pass and noise gate; at most `maxEffectSections()` (1024), sorted by Rust, touching allowed, overlapping rejected. Any problem is `InvalidFilterSettings` naming the section, and the previous sections are kept. The trim decides what is rendered; sections outside it have no effect. Outside every section the audio is untouched (bit-exact). Each section's chain is fed the dry signal from 500 ms before the section (never before the trim start), so it has settled when the section begins. At a section edge inside the rendered range, output crossfades linearly between dry and processed over 5 ms, inside the section, so switching an effect on or off never clicks; an edge at the render's own start or end needs no fade, so a section covering the whole trim is exactly the plain chain. The output doesn't depend on chunk size. |
| Waveform | `waveform(buckets)` returns min/max per bucket over all channels, values clamped to [-1, 1]. Buckets split the whole source into equal consecutive frame ranges; the count is clamped to 1..=8192 and to the frame count, never an error. Only these peaks cross the boundary. |
| High-pass | 2nd-order Butterworth (RBJ cookbook, Q = 1/√2), 12 dB/oct, `f64` state per channel. Cutoff from 20 Hz to the lower of 20 kHz and 0.45 × rate. |
| Noise gate | Threshold -96…0 dBFS. Linked-stereo peak detector (10 ms decay), 50 ms hold, 1 ms attack, 100 ms release, -60 dB floor; starts closed. A gate cannot tell noise from quiet wanted audio: it attenuates whatever is quiet. |
| Output | PCM WAV at 16 or 24 bits, chosen per render: `MatchSource` gives 8/16-bit int → 16-bit and 24/32-bit int or float → 24-bit. Conversion is `round(x × 2^(bits-1))` saturated, with no dither, so input at the same depth round-trips bit-exactly, and 16 → 24-bit widening is exact. Out-of-range samples are clamped and counted in `clippedSamples`. |
| Files | Written to a temp sibling, then fsynced and renamed, so no half-written files are left. The source is never written. Any output path that resolves to the source file (symlink, hard link, `..`, case variant) is refused. On Android, working files live in `noBackupFilesDir`: Android purges `cacheDir` under storage pressure, which once deleted a preview between rendering and playing it. The staged input is deleted right after load, and copying stops at `maxInputFileBytes()`. |
| Export (Android) | Render and validate first, then open the save dialog, then copy. Invalid settings never create a document. A cancelled, failed or orphaned dialog result cleans up its document and temp file. |
| Memory | Source decoded once (≈ 22 MiB for 60 s of 48 kHz stereo). Renders stream in 4,096-frame chunks (32 KiB). Decode allocation is fallible, so running out of memory gives an error, not an abort. |
| Threading | Three render APIs share one implementation (see [concurrency.md](concurrency.md)). `render_to_file` is synchronous, so call it off the UI thread. `render_to_file_async` runs on a Rust thread per call. `AudioEngine` runs jobs on Rust worker threads and reports events from one dispatcher thread. Settings are mutex-guarded, and every render uses a snapshot taken at its start. The demo app uses the synchronous API on one serial dispatcher. |
| Cancellation | A render checks for cancellation after every 4,096-frame chunk. A cancelled render deletes its temp file, keeps any existing file at the target, and returns `Cancelled`. A render already writing its last bytes completes instead. |

## Design: making wrong states unrepresentable

**Rust (internal).**
- **Newtypes** for values that are easy to mix up. `Millis`, `Frames`, `SampleRate` and `Channels` are distinct types, and the only ms↔frame conversions are `SampleRate` methods.
- **Parse, don't validate.** `Cutoff`, `Threshold`, `SourceRange` (trim and section spans) and `EffectSections` (sorted, non-overlapping, bounded) can only be built by checking constructors. `Cutoff` also carries the sample rate it was checked against. So the DSP and the renderer take proofs of validity instead of raw `f32`s plus "must be validated" comments.
- **Typestate.** The decoder only accepts a `Header` produced by validation. `PcmWriter` is consumed by `finish()`, and a drop guard deletes its temp file on every other path.

**At the UniFFI boundary,** only what UniFFI generates for *every* language from the Rust definitions: records (`EffectSection`, `HighPassSettings`, `NoiseGateSettings`, `TrackInfo`, `Waveform`, …), the `OutputFormat` enum, and shared constants exposed as functions (`maxInputFileBytes()`, `maxEffectSections()`). No per-language type mappings. Typestate deliberately stays inside Rust: UniFFI objects are shared, reference-counted handles, and Kotlin/Swift have no move semantics, so a "consumed" state could still be called from the foreign side.

**Android.** The screen is a sealed-type state machine (`UiModel.kt`): `NoTrack | Editing(clip, cuts, per-section effects, preview: None | Ready | Playing)`, plus one `Operation` (`Idle | Running | ExportReady | ExportDialogOpen`). States like "playing without a preview" or two operations at once can't be represented. Cuts are UI state: they split the track into sections, and only sections with an effect reach Rust. An edit makes the preview stale only if it changes the `RenderSpec` (clip, effect sections, format), so choosing a tool or selecting a section keeps it. The transitions are pure functions with JVM unit tests, and the ViewModel only performs side effects.

## Decisions

| # | Decision | Choice |
|---|---|---|
| 1 | UniFFI version / workflow | **0.33.0**, pinned with `=`. Proc-macros (no UDL), library-mode bindgen through the workspace `uniffi-bindgen` crate. |
| 2 | WAV input | See the behaviour contract above |
| 3 | Channel layout | Interleaved `f32` |
| 4 | Filters | RBJ Butterworth HPF; linked-stereo envelope gate with fixed timing |
| 5 | Concurrency | Mutex-guarded settings, snapshot per render. Synchronous, UniFFI async and event-loop APIs are all available and compared in [concurrency.md](concurrency.md); the demo app uses the synchronous one |
| 6 | File ownership | Apps stage picked documents into app-private storage and pass plain paths |
| 7 | Output format | Selectable 16/24-bit PCM WAV (default: match source), no dither |

## Testing

| Suite | Where | Runs on | What it covers |
|---|---|---|---|
| Rust unit | `crates/audio_core/src/**` (`#[cfg(test)]`) | desktop | Buffer, WAV decode/encode (8/16/24/32-bit, float, 16/24-bit writer), trim math, Butterworth response at 4 rates, gate timing, chunking invariance, render progress and cancellation |
| Rust integration | `crates/audio_core/tests/*.rs` | desktop | Public API: load contract, trims, filters, effect sections (`sections.rs`: confinement, click-free edges, trim clipping, validation), waveform peaks, output formats, source protection, plus `workflow.rs`, the complete load → edit → preview → re-edit → export flow with signal checks. `async_render.rs` covers the async API (off-thread rendering, drop-to-cancel joins the render thread, throttled progress) and `engine_events.rs` the event loop (exactly one terminal event per job, queued and running cancellation, ordering, shutdown, a panicking listener) |
| Android JVM unit | `apps/android/app/src/test` | desktop JVM | State-machine transitions (`UiModel`: cuts → sections → selection, effects per section, clip handles, stale preview), bounded staging copy, `FormInput` parsing, log-scale cutoff, formatting, error messages |
| Android bindings | `app/src/androidTest/…/AudioCoreBindingsTest.kt` | device/emulator | The real `.so` through the generated Kotlin: every error subclass, metadata, 24-bit bit-exact round trip, format resolution, effect sections, the waveform summary, concurrent renders, closed handles |
| Android API shapes | `app/src/androidTest/…/bench/StrategyContractTest.kt` | device/emulator | Every render API shape (sync, async with and without a progress listener, event loop) through the generated Kotlin: byte-identical output, concurrent use, typed errors, and real cancellation that leaves no files. `RenderStrategyBenchmark` (opt-in) compares them |
| Android UI workflow | `app/src/androidTest/…/WorkflowUiTest.kt` | device/emulator | The real screen end to end, driving the waveform by touch: pick → cut → effect on one section → clip → play → export, checking from the exported bytes that the gate stayed inside its section (system pickers stubbed with Espresso-Intents). Also handle drags, removing and clearing cuts, "Keep only this", stale-preview handling, format choice, invalid input, unsupported files, export validation before the save dialog, cancelled dialogs, orphaned dialog results |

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

## Android toolchain versions

AGP 9.5.3 (built-in Kotlin) · Kotlin Compose plugin 2.5.0 · Gradle 9.9.4 ·
compileSdk 37.2 / targetSdk 36 / minSdk 28 (UniFFI bindings need API 28) · Compose BOM 2026.12.00 ·
lifecycle 2.11.1 · JNA 5.19.1 · ABIs arm64-v8a + x86_64.
