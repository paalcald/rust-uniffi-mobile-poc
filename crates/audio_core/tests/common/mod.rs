//! Shared helpers for integration tests. All inputs are generated.
#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;

use audio_core::{
    AudioError, AudioTrack, EffectSection, HighPassSettings, NoiseGateSettings, OutputFormat,
};
use hound::{SampleFormat, WavSpec, WavWriter};

pub fn spec16(channels: u16, sample_rate: u32) -> WavSpec {
    WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 16,
        sample_format: SampleFormat::Int,
    }
}

/// Writes interleaved i16 samples.
pub fn write_i16(path: &Path, spec: WavSpec, samples: &[i16]) {
    let mut w = WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

/// Writes interleaved f32 samples as 32-bit float WAV.
pub fn write_f32(path: &Path, channels: u16, sample_rate: u32, samples: &[f32]) {
    let spec = WavSpec {
        channels,
        sample_rate,
        bits_per_sample: 32,
        sample_format: SampleFormat::Float,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

/// A ramp where every sample is unique per channel: frame `f`, channel `c`
/// holds `(f * channels + c) % 30_000`. This makes trim offsets checkable.
pub fn ramp(frames: usize, channels: u16) -> Vec<i16> {
    (0..frames * channels as usize)
        .map(|i| (i % 30_000) as i16)
        .collect()
}

/// Sine wave, interleaved and identical on every channel.
pub fn sine(freq_hz: f32, amp: f32, frames: usize, channels: u16, rate: u32) -> Vec<f32> {
    (0..frames)
        .flat_map(|f| {
            let v = amp * (2.0 * std::f32::consts::PI * freq_hz * f as f32 / rate as f32).sin();
            std::iter::repeat_n(v, channels as usize)
        })
        .collect()
}

/// Applies effects to the whole track: one section covering it.
pub fn set_effects(
    track: &AudioTrack,
    high_pass: Option<HighPassSettings>,
    noise_gate: Option<NoiseGateSettings>,
) -> Result<(), AudioError> {
    track.set_effect_sections(vec![EffectSection {
        start_ms: 0,
        end_ms: track.info().duration_ms,
        high_pass,
        noise_gate,
    }])
}

pub fn load(p: &Path) -> Result<Arc<AudioTrack>, AudioError> {
    AudioTrack::load(p.to_str().unwrap().to_owned())
}

/// Renders the track and reads the output back as interleaved i16.
pub fn render_i16(track: &AudioTrack, out: &Path) -> (audio_core::RenderInfo, WavSpec, Vec<i16>) {
    let info = track
        .render_to_file(out.to_str().unwrap().to_owned(), OutputFormat::Pcm16)
        .unwrap();
    let mut r = hound::WavReader::open(out).unwrap();
    let spec = r.spec();
    let samples = r.samples::<i16>().map(Result::unwrap).collect();
    (info, spec, samples)
}

/// RMS of one channel of interleaved samples, skipping `skip` leading frames.
pub fn rms(samples: &[f32], channels: usize, channel: usize, skip: usize) -> f32 {
    let v: Vec<f32> = samples
        .iter()
        .skip(channel)
        .step_by(channels)
        .skip(skip)
        .copied()
        .collect();
    (v.iter().map(|x| x * x).sum::<f32>() / v.len() as f32).sqrt()
}

pub fn tmp_path(dir: &tempfile::TempDir, name: &str) -> PathBuf {
    dir.path().join(name)
}

/// Goertzel magnitude of one channel at `freq_hz`; a sine of amplitude A reads ≈ A.
pub fn tone_magnitude(
    samples: &[f32],
    channels: usize,
    channel: usize,
    freq_hz: f64,
    rate: f64,
) -> f64 {
    let x: Vec<f64> = samples
        .iter()
        .skip(channel)
        .step_by(channels)
        .map(|&v| f64::from(v))
        .collect();
    let w = 2.0 * std::f64::consts::PI * freq_hz / rate;
    let (mut s1, mut s2) = (0.0, 0.0);
    for &v in &x {
        let s0 = v + 2.0 * w.cos() * s1 - s2;
        s2 = s1;
        s1 = s0;
    }
    2.0 * (s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2)
        .max(0.0)
        .sqrt()
        / x.len() as f64
}

/// Renders and reads the output back as f32 in [-1, 1).
pub fn render_f32(track: &AudioTrack, out: &Path) -> Vec<f32> {
    let (_, _, s) = render_i16(track, out);
    s.into_iter().map(|v| f32::from(v) / 32_768.0).collect()
}

/// Pads with zeros to `len` samples. Every input must be at least 1 ms long
/// (8 frames at 8 kHz), so tiny hand-written fixtures are padded.
pub fn pad<T: Default + Clone>(v: &[T], len: usize) -> Vec<T> {
    let mut out = v.to_vec();
    out.resize(len.max(v.len()), T::default());
    out
}

/// Writes interleaved integer samples at any supported bit depth.
pub fn write_int(path: &Path, channels: u16, sample_rate: u32, bits: u16, samples: &[i32]) {
    let spec = WavSpec {
        channels,
        sample_rate,
        bits_per_sample: bits,
        sample_format: SampleFormat::Int,
    };
    let mut w = WavWriter::create(path, spec).unwrap();
    for &s in samples {
        w.write_sample(s).unwrap();
    }
    w.finalize().unwrap();
}

/// Reads any integer WAV as (spec, samples as i32).
pub fn read_int(path: &Path) -> (WavSpec, Vec<i32>) {
    let mut r = hound::WavReader::open(path).unwrap();
    let spec = r.spec();
    (spec, r.samples::<i32>().map(Result::unwrap).collect())
}

/// A 24-bit ramp that uses the low byte (so 16-bit output would lose it).
pub fn ramp24(frames: usize, channels: u16) -> Vec<i32> {
    (0..frames * channels as usize)
        .map(|i| ((i as i32 * 7_919) % 8_000_000) - 4_000_000)
        .collect()
}
