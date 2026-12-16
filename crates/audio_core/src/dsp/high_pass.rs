//! Second-order (12 dB/octave) Butterworth high-pass filter.
//!
//! Coefficients follow the RBJ "Audio EQ Cookbook" HPF with Q = 1/√2. The
//! structure is transposed direct form II. Coefficients and state are `f64`:
//! at low cutoffs (for example 20 Hz at 48 kHz) the poles sit very close to
//! the unit circle, and `f32` state then degrades noticeably.
//!
//! Each channel has its own state. The state starts at zero at the first
//! rendered frame.

use crate::error::AudioError;
use crate::limits;
use crate::units::{Channels, SampleRate};

/// A high-pass cutoff checked against one sample rate: from
/// [`limits::HIGH_PASS_MIN_HZ`] to the lower of [`limits::HIGH_PASS_MAX_HZ`]
/// and 0.45 × the rate. It carries that rate, so it cannot be used to filter
/// audio at another one.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Cutoff {
    hz: f32,
    rate: SampleRate,
}

impl Cutoff {
    pub fn new(hz: f32, rate: SampleRate) -> Result<Self, AudioError> {
        let max = (limits::HIGH_PASS_MAX_NYQUIST_FRACTION * rate.hz() as f32 / 2.0)
            .min(limits::HIGH_PASS_MAX_HZ);
        if hz.is_finite() && (limits::HIGH_PASS_MIN_HZ..=max).contains(&hz) {
            Ok(Self { hz, rate })
        } else {
            Err(AudioError::InvalidFilterSettings {
                detail: format!(
                    "high-pass cutoff {hz} Hz outside {}–{max} Hz at {} Hz",
                    limits::HIGH_PASS_MIN_HZ,
                    rate.hz()
                ),
            })
        }
    }
}

#[derive(Debug, Clone, Copy)]
struct Coefs {
    b0: f64,
    b1: f64,
    b2: f64,
    a1: f64,
    a2: f64,
}

impl Coefs {
    fn high_pass(cutoff: Cutoff) -> Self {
        let q = std::f64::consts::FRAC_1_SQRT_2;
        let w0 = 2.0 * std::f64::consts::PI * f64::from(cutoff.hz) / f64::from(cutoff.rate.hz());
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / (2.0 * q);
        let a0 = 1.0 + alpha;
        Self {
            b0: (1.0 + cos) / 2.0 / a0,
            b1: -(1.0 + cos) / a0,
            b2: (1.0 + cos) / 2.0 / a0,
            a1: -2.0 * cos / a0,
            a2: (1.0 - alpha) / a0,
        }
    }
}

/// Stateful filter for streaming: call [`HighPass::process`] on consecutive
/// chunks of one stream. The output doesn't depend on how the stream is
/// chunked.
pub(crate) struct HighPass {
    c: Coefs,
    channels: Channels,
    /// (z1, z2) per channel, on the stack.
    state: [(f64, f64); Channels::MAX],
}

impl HighPass {
    pub fn new(cutoff: Cutoff, channels: Channels) -> Self {
        Self {
            c: Coefs::high_pass(cutoff),
            channels,
            state: Default::default(),
        }
    }

    /// Filters whole interleaved frames in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        let c = self.c;
        for frame in samples.chunks_exact_mut(self.channels.count()) {
            for (x, (z1, z2)) in frame.iter_mut().zip(self.state.iter_mut()) {
                let input = f64::from(*x);
                let y = c.b0 * input + *z1;
                *z1 = c.b1 * input - c.a1 * y + *z2;
                *z2 = c.b2 * input - c.a2 * y;
                *x = y as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::dsp::tone_magnitude;

    fn cutoff(hz: f32, rate: u32) -> Result<Cutoff, AudioError> {
        Cutoff::new(hz, SampleRate::new(rate).unwrap())
    }

    fn hp(hz: f32, rate: u32, channels: usize) -> HighPass {
        let ch = Channels::new(channels as u16).unwrap();
        HighPass::new(cutoff(hz, rate).unwrap(), ch)
    }

    fn sine(freq: f64, rate: u32, secs: f64, channels: usize) -> Vec<f32> {
        let n = (secs * f64::from(rate)) as usize;
        (0..n)
            .flat_map(|i| {
                let v = (0.5
                    * (2.0 * std::f64::consts::PI * freq * i as f64 / f64::from(rate)).sin())
                    as f32;
                std::iter::repeat_n(v, channels)
            })
            .collect()
    }

    /// Gain in dB at `freq` after settling (the first 0.2 s is dropped).
    fn gain_db(freq: f64, cutoff: f32, rate: u32) -> f64 {
        let mut x = sine(freq, rate, 1.0, 1);
        hp(cutoff, rate, 1).process(&mut x);
        let settled = &x[(rate / 5) as usize..];
        20.0 * (tone_magnitude(settled, 1, 0, freq, f64::from(rate)) / 0.5).log10()
    }

    #[test]
    fn butterworth_response_at_several_rates() {
        for rate in [8_000, 44_100, 48_000, 96_000] {
            // -3 dB at cutoff, about -24 dB two octaves below, flat above.
            assert!(
                (gain_db(200.0, 200.0, rate) + 3.01).abs() < 0.2,
                "{rate}: cutoff"
            );
            assert!(gain_db(50.0, 200.0, rate) < -23.0, "{rate}: stopband");
            assert!(
                gain_db(2_000.0, 200.0, rate).abs() < 0.1,
                "{rate}: passband"
            );
        }
    }

    #[test]
    fn low_cutoff_is_stable_with_f64_state() {
        // 20 Hz at 96 kHz: poles very close to the unit circle.
        assert!(gain_db(5.0, 20.0, 96_000) < -20.0);
        assert!(gain_db(500.0, 20.0, 96_000).abs() < 0.05);
    }

    #[test]
    fn removes_dc() {
        let mut x = vec![0.5f32; 48_000];
        hp(20.0, 48_000, 1).process(&mut x);
        assert!(x[24_000..].iter().all(|v| v.abs() < 1e-4));
    }

    #[test]
    fn stereo_channels_have_independent_state() {
        // L = 50 Hz, R = 2 kHz. Shared state would leak one into the other.
        let rate = 48_000;
        let l = sine(50.0, rate, 1.0, 1);
        let r = sine(2_000.0, rate, 1.0, 1);
        let mut x: Vec<f32> = l.iter().zip(&r).flat_map(|(&a, &b)| [a, b]).collect();
        hp(200.0, rate, 2).process(&mut x);
        let settled = &x[2 * 9_600..];
        assert!(tone_magnitude(settled, 2, 0, 50.0, 48_000.0) < 0.5 * 0.07);
        assert!(tone_magnitude(settled, 2, 1, 2_000.0, 48_000.0) > 0.5 * 0.98);
        assert!(tone_magnitude(settled, 2, 1, 50.0, 48_000.0) < 1e-3);
    }

    #[test]
    fn full_scale_noise_stays_finite() {
        // Deterministic LCG noise at ±1.
        let mut s = 1u32;
        let mut x: Vec<f32> = (0..96_000)
            .map(|_| {
                s = s.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                if s >> 31 == 1 { 1.0 } else { -1.0 }
            })
            .collect();
        hp(20.0, 48_000, 2).process(&mut x);
        assert!(x.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn chunking_does_not_change_output() {
        let x = sine(50.0, 48_000, 0.5, 2);
        let mut whole = x.clone();
        hp(100.0, 48_000, 2).process(&mut whole);
        let mut chunked = x;
        let mut hp = hp(100.0, 48_000, 2);
        for c in chunked.chunks_mut(2 * 37) {
            hp.process(c);
        }
        assert_eq!(whole, chunked);
    }

    #[test]
    fn validation_range() {
        assert!(cutoff(20.0, 48_000).is_ok());
        // 0.9 × Nyquist = 0.45 × rate: 19 845 Hz at 44.1 kHz.
        assert!(cutoff(19_845.0, 44_100).is_ok());
        assert!(cutoff(19_846.0, 44_100).is_err());
        // At 48 kHz the 20 kHz cap is lower than 0.45 × rate (21.6 kHz).
        assert!(cutoff(20_000.0, 48_000).is_ok());
        assert!(cutoff(20_001.0, 48_000).is_err());
        assert!(cutoff(3_600.0, 8_000).is_ok());
        assert!(cutoff(3_601.0, 8_000).is_err());
        assert!(cutoff(20_000.0, 192_000).is_ok());
        assert!(cutoff(20_001.0, 192_000).is_err());
        for bad in [0.0, 19.9, -100.0, f32::NAN, f32::INFINITY] {
            assert!(cutoff(bad, 48_000).is_err(), "{bad}");
        }
    }
}
