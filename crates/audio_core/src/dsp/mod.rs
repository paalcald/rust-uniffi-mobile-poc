//! Offline DSP on interleaved `f32` buffers. Ordinary Rust, not exported.

use crate::units::SampleRate;

pub(crate) mod high_pass;
pub(crate) mod noise_gate;
pub(crate) mod sections;

/// One-pole smoothing coefficient for a time constant in seconds: each
/// sample moves `1 - coef` of the way toward the target.
pub(crate) fn one_pole_coef(seconds: f64, rate: SampleRate) -> f64 {
    (-1.0 / rate.frames_in_seconds(seconds)).exp()
}

pub(crate) fn db_to_linear(db: f64) -> f64 {
    10f64.powf(db / 20.0)
}

/// Goertzel magnitude of one channel at `freq_hz`, normalised so a sine of
/// amplitude `A` reads about `A`. Test helper only.
#[cfg(test)]
pub(crate) fn tone_magnitude(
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
    let power = s1 * s1 + s2 * s2 - 2.0 * w.cos() * s1 * s2;
    2.0 * power.max(0.0).sqrt() / x.len() as f64
}
