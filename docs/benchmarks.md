# Benchmarks

Produced by `crates/audio_core/examples/bench.rs`, which uses only the public
API and generated 16-bit PCM inputs (a 440 Hz tone, 50 Hz rumble and
deterministic noise).

- **Load** = open + validate + decode to `f32`.
- **Renders** trim 1 s off each end (so 58 s of output for a 60 s input) and
  include writing, `fsync` and renaming the 16-bit WAV. High-pass 100 Hz,
  gate -45 dBFS.
- Values are the median (min) of 7 runs after one warm-up run, as wall time.

```sh
# Desktop
cargo run --release -p audio_core --example bench

# Android (device or emulator) via adb. A manual measurement outside the app
# build, so it uses the optional `cargo install cargo-ndk` helper for linking.
cargo ndk -t arm64-v8a -P 28 build --release -p audio_core --example bench   # x86_64 for the emulator
adb push target/aarch64-linux-android/release/examples/bench /data/local/tmp/audio_bench
adb shell 'mkdir -p /data/local/tmp/w && /data/local/tmp/audio_bench /data/local/tmp/w'
```

## Desktop: 2026-12-16

Release build · Linux x86_64 · Intel Core i7-1260P (12 cores / 16 threads) · 30 GB RAM · NVMe

| Input | Load | Trim only | High-pass | Noise gate | Combined |
|---|---|---|---|---|---|
| 60 s stereo 48 kHz | 49.3 ms (48.4) | 23.8 ms (23.6) | 36.5 ms (35.5) | 34.8 ms (34.2) | 46.3 ms (46.1) |
| 60 s stereo 44.1 kHz | 45.6 ms (45.3) | 22.1 ms (21.8) | 32.9 ms (32.6) | 31.9 ms (31.5) | 42.6 ms (42.5) |
| 60 s mono 48 kHz | 25.1 ms (24.3) | 12.2 ms (12.1) | 23.4 ms (22.7) | 21.9 ms (21.7) | 32.9 ms (32.4) |
| 10 s stereo 48 kHz | 8.2 ms (8.0) | 3.2 ms (3.2) | 4.8 ms (4.7) | 4.6 ms (4.5) | 6.4 ms (6.3) |

## Android emulator: 2026-12-16

Release build · Android 16 emulator (`sdk_gphone64_x86_64`, KVM) on the
desktop above.

| Input | Load | Trim only | High-pass | Noise gate | Combined |
|---|---|---|---|---|---|
| 60 s stereo 48 kHz | 39.8 ms (37.9) | 24.0 ms (22.5) | 35.1 ms (34.5) | 33.5 ms (32.5) | 46.5 ms (44.4) |
| 60 s stereo 44.1 kHz | 38.2 ms (37.1) | 21.5 ms (20.2) | 33.8 ms (33.4) | 31.5 ms (29.6) | 43.5 ms (41.5) |
| 60 s mono 48 kHz | 20.7 ms (20.2) | 14.0 ms (12.1) | 25.6 ms (23.2) | 22.3 ms (21.1) | 34.0 ms (32.7) |
| 10 s stereo 48 kHz | 6.2 ms (6.2) | 6.5 ms (4.9) | 7.5 ms (6.2) | 6.3 ms (5.9) | 7.5 ms (7.3) |

> ⚠️ **This is not a phone measurement.** The emulator runs on the desktop
> CPU through KVM, so these numbers confirm the Android build performs
> normally and say nothing about real devices. Run the commands above on
> physical arm64 Android and iOS devices before making mobile performance
> claims, and add the results here.

In the app, the status line shows the render time of each preview and export
(the demo's 4 s stereo file rendered in 4–7 ms on the emulator).

## Reading the numbers

- In-memory DSP is cheap. On desktop, adding the high-pass filter or the gate
  costs about 11–13 ms per minute of stereo audio, and both together about
  23 ms (DSP alone about 2,500× real time; with export about 1,250×).
- A trim-only render is mostly file I/O: 11 MB written and fsynced.
- Peak extra memory during a render is one 4,096-frame chunk (32 KiB stereo),
  because rendering streams. The decoded source is about 22 MiB for 60 s of
  48 kHz stereo.
- Nothing here justifies SIMD, multithreading or chunked decoding yet (plan §12).
