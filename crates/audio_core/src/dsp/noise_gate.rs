//! Downward noise gate with a linked-stereo detector.
//!
//! A gate attenuates material whose level is below a threshold. It does
//! **not** tell noise apart from quiet wanted audio, such as a soft word
//! or a reverb tail. It only reduces whatever is quiet.
//!
//! Per frame:
//! 1. **Detector:** the peak of |x| over all channels (linked, so both
//!    channels get the same gain and the stereo image doesn't shift). It
//!    rises instantly and decays with a 10 ms time constant.
//! 2. **Decision:** the gate is open while the detector is at or above the
//!    threshold, and stays open for a 50 ms hold afterwards, so it doesn't
//!    chatter on waveform troughs and short gaps.
//! 3. **Gain:** smoothed toward 1.0 (open) with a 1 ms attack, or toward the
//!    floor (closed) with a 100 ms release. The floor is -60 dB rather than
//!    silence, so transitions sound natural and are click-free.
//!
//! The gain starts closed at the first rendered frame, so material that is
//! below the threshold from the start is never let through. Loud material at
//! the start fades in over the 1 ms attack.
//!
//! Only the threshold is a user setting. The time constants are fixed
//! internal defaults for the PoC.

use super::{db_to_linear, one_pole_coef};
use crate::error::AudioError;
use crate::limits;
use crate::units::{Channels, SampleRate};

const DETECTOR_RELEASE_S: f64 = 0.010;
const HOLD_S: f64 = 0.050;
const ATTACK_S: f64 = 0.001;
const RELEASE_S: f64 = 0.100;
pub(crate) const FLOOR_DB: f64 = -60.0;

/// A gate threshold in dBFS within [`limits::NOISE_GATE_MIN_DB`] ..=
/// [`limits::NOISE_GATE_MAX_DB`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Threshold(f32);

impl Threshold {
    pub fn new(dbfs: f32) -> Result<Self, AudioError> {
        let (lo, hi) = (limits::NOISE_GATE_MIN_DB, limits::NOISE_GATE_MAX_DB);
        if dbfs.is_finite() && (lo..=hi).contains(&dbfs) {
            Ok(Self(dbfs))
        } else {
            Err(AudioError::InvalidFilterSettings {
                detail: format!("noise-gate threshold {dbfs} dBFS outside {lo}–{hi} dBFS"),
            })
        }
    }

    pub fn dbfs(self) -> f32 {
        self.0
    }
}

/// Stateful gate for streaming: call [`NoiseGate::process`] on consecutive
/// chunks of one stream. The output doesn't depend on how the stream is
/// chunked.
pub(crate) struct NoiseGate {
    channels: Channels,
    threshold: f64,
    floor: f64,
    det_coef: f64,
    attack: f64,
    release: f64,
    hold_frames: u32,
    env: f64,
    hold: u32,
    gain: f64,
}

impl NoiseGate {
    pub fn new(threshold: Threshold, rate: SampleRate, channels: Channels) -> Self {
        let floor = db_to_linear(FLOOR_DB);
        Self {
            channels,
            threshold: db_to_linear(f64::from(threshold.dbfs())),
            floor,
            det_coef: one_pole_coef(DETECTOR_RELEASE_S, rate),
            attack: one_pole_coef(ATTACK_S, rate),
            release: one_pole_coef(RELEASE_S, rate),
            hold_frames: rate.frames_in_seconds(HOLD_S) as u32,
            env: 0.0,
            hold: 0,
            gain: floor,
        }
    }

    /// Gates whole interleaved frames in place.
    pub fn process(&mut self, samples: &mut [f32]) {
        for frame in samples.chunks_exact_mut(self.channels.count()) {
            let peak = frame.iter().fold(0.0f64, |m, &x| m.max(f64::from(x.abs())));
            self.env = if peak > self.env {
                peak
            } else {
                self.det_coef * self.env + (1.0 - self.det_coef) * peak
            };

            let open = if self.env >= self.threshold {
                self.hold = self.hold_frames;
                true
            } else if self.hold > 0 {
                self.hold -= 1;
                true
            } else {
                false
            };

            let (target, coef) = if open {
                (1.0, self.attack)
            } else {
                (self.floor, self.release)
            };
            self.gain = target + coef * (self.gain - target);

            for x in frame.iter_mut() {
                *x = (f64::from(*x) * self.gain) as f32;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn gate(db: f32, rate: u32, channels: usize) -> NoiseGate {
        NoiseGate::new(
            Threshold::new(db).unwrap(),
            SampleRate::new(rate).unwrap(),
            Channels::new(channels as u16).unwrap(),
        )
    }

    const RATE: u32 = 48_000;

    fn ms(n: f64) -> usize {
        (n * f64::from(RATE) / 1000.0) as usize
    }

    /// Mono 1 kHz sine at `db` dBFS.
    fn tone(db: f64, frames: usize) -> Vec<f32> {
        let a = db_to_linear(db);
        (0..frames)
            .map(|i| {
                (a * (2.0 * std::f64::consts::PI * 1_000.0 * i as f64 / f64::from(RATE)).sin())
                    as f32
            })
            .collect()
    }

    fn rms(x: &[f32]) -> f64 {
        (x.iter().map(|&v| f64::from(v).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
    }

    fn atten_db(out: &[f32], inp: &[f32]) -> f64 {
        20.0 * (rms(out) / rms(inp)).log10()
    }

    #[test]
    fn silence_stays_silent() {
        let mut x = vec![0.0f32; RATE as usize];
        gate(-40.0, RATE, 2).process(&mut x);
        assert!(x.iter().all(|&v| v == 0.0));
    }

    #[test]
    fn signal_below_threshold_is_attenuated_to_the_floor() {
        let inp = tone(-50.0, RATE as usize);
        let mut out = inp.clone();
        gate(-40.0, RATE, 1).process(&mut out);
        // Starts closed, so it's at the floor from the start.
        assert!((atten_db(&out, &inp) - FLOOR_DB).abs() < 0.5);
    }

    #[test]
    fn signal_above_threshold_passes_after_attack() {
        let inp = tone(-20.0, RATE as usize);
        let mut out = inp.clone();
        gate(-40.0, RATE, 1).process(&mut out);
        // Fully open within ~10 attack time constants.
        let from = ms(10.0);
        assert!(atten_db(&out[from..], &inp[from..]).abs() < 0.01);
    }

    #[test]
    fn closes_smoothly_after_hold_when_signal_drops() {
        let mut inp = tone(-20.0, ms(500.0));
        inp.extend(tone(-60.0, ms(1000.0)));
        let mut out = inp.clone();
        gate(-40.0, RATE, 1).process(&mut out);

        let drop = ms(500.0);
        let window = |start_ms: f64| {
            let s = drop + ms(start_ms);
            atten_db(&out[s..s + ms(5.0)], &inp[s..s + ms(5.0)])
        };
        // During hold (+ detector decay), still fully open.
        assert!(
            window(20.0).abs() < 0.1,
            "closed during hold: {}",
            window(20.0)
        );
        // Release is gradual: partly closed after one time constant past hold...
        let mid = window(60.0 + 100.0);
        assert!(mid < -3.0 && mid > -20.0, "release not gradual: {mid}");
        // ...and at the floor well after.
        assert!(
            (window(990.0) - FLOOR_DB).abs() < 1.0,
            "not at floor: {}",
            window(990.0)
        );
    }

    #[test]
    fn short_gap_is_bridged_by_hold() {
        let mut inp = tone(-20.0, ms(300.0));
        inp.extend(vec![0.0; ms(20.0)]);
        inp.extend(tone(-20.0, ms(300.0)));
        let mut out = inp.clone();
        gate(-40.0, RATE, 1).process(&mut out);
        let after = ms(320.0);
        // No re-attack after a 20 ms gap: the gain stayed at 1.
        assert!(atten_db(&out[after..after + ms(2.0)], &inp[after..after + ms(2.0)]).abs() < 0.01);
    }

    #[test]
    fn stereo_is_linked() {
        // L loud, R below threshold: R must get L's gain (no gating of R alone).
        let l = tone(-20.0, RATE as usize);
        let r = tone(-60.0, RATE as usize);
        let mut x: Vec<f32> = l.iter().zip(&r).flat_map(|(&a, &b)| [a, b]).collect();
        gate(-40.0, RATE, 2).process(&mut x);
        let r_out: Vec<f32> = x.iter().skip(1).step_by(2).copied().collect();
        let from = ms(10.0);
        assert!(atten_db(&r_out[from..], &r[from..]).abs() < 0.01);
    }

    #[test]
    fn extreme_input_stays_finite() {
        let mut x = vec![f32::MAX, -f32::MAX, 1e-38, 0.0];
        gate(0.0, RATE, 2).process(&mut x);
        assert!(x.iter().all(|v| v.is_finite()));
    }

    #[test]
    fn chunking_does_not_change_output() {
        let mut x = tone(-20.0, ms(300.0));
        x.extend(tone(-60.0, ms(300.0)));
        let mut whole = x.clone();
        gate(-40.0, RATE, 1).process(&mut whole);
        let mut g = gate(-40.0, RATE, 1);
        for c in x.chunks_mut(41) {
            g.process(c);
        }
        assert_eq!(whole, x);
    }

    #[test]
    fn validation_range() {
        assert!(Threshold::new(-96.0).is_ok());
        assert!(Threshold::new(0.0).is_ok());
        for bad in [-96.1, 0.1, f32::NAN, f32::NEG_INFINITY] {
            assert!(Threshold::new(bad).is_err(), "{bad}");
        }
    }
}
