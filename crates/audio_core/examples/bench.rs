//! Reproducible benchmark of the public API with generated inputs.
//!
//!     cargo run --release -p audio_core --example bench [-- <work_dir>] [--iterations N]
//!
//! For every input, measures load (open + decode) and the four render
//! variants the plan lists (trim only, high-pass, noise gate, all
//! combined, each including the 16-bit WAV export) and reports the median
//! and minimum wall time. Prints a Markdown table.
//!
//! It needs no extra dependencies, so the same binary can run on Android:
//! build it with cargo-ndk and run it through `adb shell` (see README).

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use audio_core::{AudioTrack, EffectSection, HighPassSettings, NoiseGateSettings, OutputFormat};

struct Input {
    name: &'static str,
    rate: u32,
    channels: u16,
    secs: u32,
}

const INPUTS: &[Input] = &[
    Input {
        name: "60 s stereo 48 kHz",
        rate: 48_000,
        channels: 2,
        secs: 60,
    },
    Input {
        name: "60 s stereo 44.1 kHz",
        rate: 44_100,
        channels: 2,
        secs: 60,
    },
    Input {
        name: "60 s mono 48 kHz",
        rate: 48_000,
        channels: 1,
        secs: 60,
    },
    Input {
        name: "10 s stereo 48 kHz",
        rate: 48_000,
        channels: 2,
        secs: 10,
    },
];

fn main() {
    let mut args = std::env::args().skip(1);
    let mut dir = std::env::temp_dir().join("audio_core_bench");
    let mut iterations = 7usize;
    while let Some(a) = args.next() {
        match a.as_str() {
            "--iterations" => {
                iterations = args
                    .next()
                    .and_then(|n| n.parse().ok())
                    .expect("--iterations N")
            }
            other => dir = PathBuf::from(other),
        }
    }
    std::fs::create_dir_all(&dir).expect("create work dir");

    println!(
        "audio_core {} · {} · {} · {iterations} iterations, median (min)\n",
        audio_core::core_version(),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("| Input | Load | Trim only | High-pass | Noise gate | Combined |");
    println!("|---|---|---|---|---|---|");

    for input in INPUTS {
        let src = dir.join("bench_src.wav");
        write_input(&src, input);
        let out = dir.join("bench_out.wav");
        let out_s = out.to_str().unwrap().to_owned();
        let src_s = src.to_str().unwrap().to_owned();

        let load = measure(iterations, || {
            AudioTrack::load(src_s.clone()).unwrap();
        });

        let track = AudioTrack::load(src_s.clone()).unwrap();
        let full_ms = track.info().duration_ms;
        // Trim 1 s off each end, as a typical edit.
        let (start, end) = (1_000, full_ms - 1_000);
        let hp = Some(HighPassSettings { cutoff_hz: 100.0 });
        let gate = Some(NoiseGateSettings {
            threshold_db: -45.0,
        });

        let render = |hp_on: bool, gate_on: bool| {
            track.set_trim(start, end).unwrap();
            track
                .set_effect_sections(vec![EffectSection {
                    start_ms: 0,
                    end_ms: full_ms,
                    high_pass: if hp_on { hp } else { None },
                    noise_gate: if gate_on { gate } else { None },
                }])
                .unwrap();
            measure(iterations, || {
                track
                    .render_to_file(out_s.clone(), OutputFormat::Pcm16)
                    .unwrap();
            })
        };
        let trim = render(false, false);
        let high = render(true, false);
        let gated = render(false, true);
        let all = render(true, true);

        println!(
            "| {} | {} | {} | {} | {} | {} |",
            input.name,
            fmt(load),
            fmt(trim),
            fmt(high),
            fmt(gated),
            fmt(all)
        );
        let _ = std::fs::remove_file(&src);
        let _ = std::fs::remove_file(&out);
    }
}

/// Returns (median, min).
fn measure(n: usize, mut f: impl FnMut()) -> (Duration, Duration) {
    f(); // warm-up: page cache, allocator
    let mut t: Vec<Duration> = (0..n)
        .map(|_| {
            let s = Instant::now();
            f();
            s.elapsed()
        })
        .collect();
    t.sort();
    (t[n / 2], t[0])
}

fn fmt((median, min): (Duration, Duration)) -> String {
    format!(
        "{:.1} ms ({:.1})",
        median.as_secs_f64() * 1e3,
        min.as_secs_f64() * 1e3
    )
}

/// 16-bit PCM: speech-band tone + 50 Hz rumble + deterministic noise.
fn write_input(path: &Path, i: &Input) {
    let spec = hound::WavSpec {
        channels: i.channels,
        sample_rate: i.rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let mut w = hound::WavWriter::create(path, spec).unwrap();
    let mut seed = 0x1234_5678u32;
    for f in 0..(i.secs * i.rate) {
        let t = f as f32 / i.rate as f32;
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let noise = (seed >> 16) as f32 / 65_536.0 - 0.5;
        let v = 0.3 * (2.0 * std::f32::consts::PI * 440.0 * t).sin()
            + 0.2 * (2.0 * std::f32::consts::PI * 50.0 * t).sin()
            + 0.01 * noise;
        for _ in 0..i.channels {
            w.write_sample((v * 32_767.0) as i16).unwrap();
        }
    }
    w.finalize().unwrap();
}
