//! Applies effect sections to the rendered stream.
//!
//! Each section has its own chain (high-pass → noise gate). Sections never
//! overlap, so at any frame at most one chain's output is used:
//!
//! - **Outside every section** the dry signal is passed through untouched,
//!   so a render without effects stays bit-exact.
//! - **Warm-up:** a chain starts [`WARMUP_MS`] before its section (or at the
//!   render start, if later) and is fed the dry signal, so the filter and
//!   the gate's detector have settled when the section begins. Audio before
//!   the render start never reaches a chain.
//! - **Crossfade:** at a section edge inside the rendered range, the output
//!   moves linearly between dry and processed over [`FADE_MS`] (at most half
//!   the section), within the section. Switching a filter on or off
//!   mid-stream would otherwise jump between two different waveforms, which
//!   is an audible click. An edge at the render start or end needs no fade,
//!   so a section covering the whole render is exactly the plain chain.
//! - **Touching sections** crossfade from one chain straight into the next:
//!   the earlier chain keeps running through the later one's fade-in, so the
//!   output never dips back to dry at the cut. (Touching sections with equal
//!   effects were already merged into one by validation.)
//!
//! Everything is computed per absolute frame and each chain sees the same
//! frames in the same order whatever the chunk size, so the output doesn't
//! depend on how the render is chunked.

use super::high_pass::HighPass;
use super::noise_gate::NoiseGate;
use crate::edit::settings::{EffectSections, SourceRange};
use crate::units::{Channels, Frames, Millis, SampleRate};

/// Length of the dry ↔ processed crossfade at a section edge.
pub(crate) const FADE_MS: u64 = 5;

/// How long a chain runs before its section starts. 500 ms covers the
/// gate's hold and release and the high-pass settling time at 20 Hz many
/// times over, while bounding the extra work per section.
pub(crate) const WARMUP_MS: u64 = 500;

/// One section's chain and where it applies, in absolute source frames.
struct Section {
    /// First frame fed to the chain.
    warm_from: usize,
    /// The section, clipped to the rendered range.
    start: usize,
    end: usize,
    /// Fade length in frames: [`FADE_MS`], at most half the section.
    fade: usize,
    fade_in: bool,
    fade_out: bool,
    /// Frames past `end` that the chain keeps contributing to, fading out
    /// while the next (touching) section fades in. 0 when nothing touches.
    tail: usize,
    high_pass: Option<HighPass>,
    gate: Option<NoiseGate>,
}

impl Section {
    /// Processed weight at `frame` (0 = dry, 1 = processed), for frames in
    /// `start .. end + tail`.
    fn weight(&self, frame: usize) -> f64 {
        if frame >= self.end {
            // Mirror of the next section's fade-in, so the two sum to 1.
            return 1.0 - (frame - self.end + 1) as f64 / self.tail as f64;
        }
        let mut w = 1.0f64;
        if self.fade_in {
            w = w.min((frame - self.start + 1) as f64 / self.fade as f64);
        }
        if self.fade_out {
            w = w.min((self.end - frame) as f64 / self.fade as f64);
        }
        w
    }
}

pub(crate) struct SectionMixer {
    sections: Vec<Section>,
    channels: Channels,
    /// One chunk of a chain's output. Reused, so the render allocates once.
    scratch: Vec<f32>,
}

impl SectionMixer {
    /// The active sections of `effects` that intersect `render`.
    pub fn new(
        effects: &EffectSections,
        render: SourceRange,
        rate: SampleRate,
        channels: Channels,
    ) -> Self {
        let (r_start, r_end) = (render.start().get(), render.end().get());
        let warmup = rate.frame_at(Millis::new(WARMUP_MS)).get();
        let fade = rate.frame_at(Millis::new(FADE_MS)).get().max(1);
        let mut sections: Vec<Section> = effects
            .active()
            .filter_map(|s| {
                let (start, end) = (s.range.start().get(), s.range.end().get());
                let (clip_start, clip_end) = (start.max(r_start), end.min(r_end));
                (clip_start < clip_end).then(|| Section {
                    warm_from: start.saturating_sub(warmup).max(r_start),
                    start: clip_start,
                    end: clip_end,
                    fade: fade.min((clip_end - clip_start) / 2).max(1),
                    fade_in: start > r_start,
                    fade_out: end < r_end,
                    tail: 0,
                    high_pass: s.high_pass.map(|c| HighPass::new(c, channels)),
                    gate: s.noise_gate.map(|t| NoiseGate::new(t, rate, channels)),
                })
            })
            .collect();
        for i in 1..sections.len() {
            let (before, after) = sections.split_at_mut(i);
            let (prev, next) = (&mut before[i - 1], &mut after[0]);
            if prev.end == next.start {
                prev.fade_out = false;
                prev.tail = next.fade;
            }
        }
        Self {
            sections,
            channels,
            scratch: Vec::new(),
        }
    }

    /// Mixes the sections into `out`, which holds `dry` (the source frames
    /// starting at `first`) on entry. Call it on consecutive chunks.
    ///
    /// Each section adds `weight × (processed − dry)` to `out`. Weights of
    /// sections sharing a frame (a tail and the next fade-in) sum to at
    /// most 1; a frame with weight 1 is set to the processed sample exactly.
    pub fn process(&mut self, first: Frames, dry: &[f32], out: &mut [f32]) {
        let ch = self.channels.count();
        let (c_start, c_end) = (first.get(), first.get() + dry.len() / ch);
        for s in &mut self.sections {
            let (a, b) = (s.warm_from.max(c_start), (s.end + s.tail).min(c_end));
            if a >= b {
                continue;
            }
            let wet = &mut self.scratch;
            wet.clear();
            wet.extend_from_slice(&dry[(a - c_start) * ch..(b - c_start) * ch]);
            if let Some(hp) = &mut s.high_pass {
                hp.process(wet);
            }
            if let Some(g) = &mut s.gate {
                g.process(wet);
            }
            for frame in s.start.max(a)..b {
                let w = s.weight(frame);
                let (o, i) = ((frame - c_start) * ch, (frame - a) * ch);
                for (out, (&d, &p)) in out[o..o + ch]
                    .iter_mut()
                    .zip(dry[o..o + ch].iter().zip(&wet[i..i + ch]))
                {
                    *out = if w >= 1.0 {
                        p
                    } else {
                        (f64::from(*out) + w * (f64::from(p) - f64::from(d))) as f32
                    };
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::audio::buffer::AudioBuffer;
    use crate::edit::settings::SectionRequest;

    const RATE: u32 = 48_000;

    fn source(frames: usize) -> AudioBuffer {
        // Stereo 50 Hz + 3 kHz, different per channel.
        let samples = (0..frames)
            .flat_map(|i| {
                let t = i as f32 / RATE as f32;
                let lo = 0.4 * (2.0 * std::f32::consts::PI * 50.0 * t).sin();
                let hi = 0.2 * (2.0 * std::f32::consts::PI * 3_000.0 * t).sin();
                [lo + hi, lo - hi]
            })
            .collect();
        AudioBuffer::new(samples, Channels::Stereo, SampleRate::new(RATE).unwrap())
    }

    fn sections(b: &AudioBuffer) -> EffectSections {
        let req = |start, end, hp, gate| SectionRequest {
            start: Millis::new(start),
            end: Millis::new(end),
            high_pass_hz: hp,
            noise_gate_db: gate,
        };
        EffectSections::new(
            &[
                req(100, 300, Some(200.0), None),
                req(300, 301, None, Some(-10.0)),
                req(600, 900, Some(80.0), Some(-30.0)),
            ],
            b,
        )
        .unwrap()
    }

    /// Mixes the whole of `b` in chunks of `chunk` frames.
    fn mix(b: &AudioBuffer, render: SourceRange, chunk: usize) -> Vec<f32> {
        let mut m = SectionMixer::new(&sections(b), render, b.rate(), b.channels());
        let dry = b.samples_in(render);
        let mut out = dry.to_vec();
        for (i, (d, o)) in dry
            .chunks(2 * chunk)
            .zip(out.chunks_mut(2 * chunk))
            .enumerate()
        {
            m.process(Frames::new(render.start().get() + i * chunk), d, o);
        }
        out
    }

    #[test]
    fn chunking_does_not_change_output() {
        let b = source(48_000);
        let render = SourceRange::new(Millis::new(50), Millis::new(950), &b).unwrap();
        let whole = mix(&b, render, 48_000);
        assert_ne!(whole, b.samples_in(render), "sections had no effect");
        for chunk in [1, 37, 240, 4_096] {
            assert_eq!(mix(&b, render, chunk), whole, "chunk {chunk}");
        }
    }

    #[test]
    fn crossfade_ramps_within_the_section() {
        let section = |start, end, fade_in, fade_out, tail| Section {
            warm_from: 0,
            start,
            end,
            fade: 240,
            fade_in,
            fade_out,
            tail,
            high_pass: None,
            gate: None,
        };
        let s = section(1_000, 2_000, true, true, 0);
        assert_eq!(s.weight(1_000), 1.0 / 240.0);
        assert_eq!(s.weight(1_239), 1.0);
        assert_eq!(s.weight(1_500), 1.0);
        assert_eq!(s.weight(1_999), 1.0 / 240.0);
        // Without fades (edges at the render's own edges) it is fully on.
        let plain = section(1_000, 2_000, false, false, 0);
        assert_eq!(plain.weight(1_000), 1.0);
        assert_eq!(plain.weight(1_999), 1.0);
        // A tail mirrors the next section's fade-in: the two sum to 1.
        let next = section(2_000, 3_000, true, false, 0);
        let tailed = section(1_000, 2_000, false, false, next.fade);
        assert_eq!(tailed.weight(1_999), 1.0);
        for f in 2_000..2_000 + next.fade {
            assert!(
                (tailed.weight(f) + next.weight(f) - 1.0).abs() < 1e-12,
                "frame {f}"
            );
        }
        assert_eq!(tailed.weight(2_000 + next.fade - 1), 0.0);
    }

    /// Sample-to-sample jump of the left channel, the largest in `x`.
    fn max_step(x: &[f32]) -> f32 {
        x.chunks(2)
            .zip(x.chunks(2).skip(1))
            .map(|(a, b)| (b[0] - a[0]).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn touching_sections_crossfade_without_a_dry_gap() {
        let b = source(48_000);
        let render = SourceRange::whole(&b);
        let req = |start, end, hp| SectionRequest {
            start: Millis::new(start),
            end: Millis::new(end),
            high_pass_hz: Some(hp),
            noise_gate_db: None,
        };
        let fx = EffectSections::new(&[req(0, 500, 400.0), req(500, 1_000, 300.0)], &b).unwrap();
        let mut m = SectionMixer::new(&fx, render, b.rate(), b.channels());
        let dry = b.samples_in(render);
        let mut out = dry.to_vec();
        m.process(render.start(), dry, &mut out);
        // Around the cut the 50 Hz rumble stays filtered by one chain or
        // the other: no frame gets close to the dry signal's 0.6 peak.
        let cut = 24_000;
        let around = &out[(cut - 480) * 2..(cut + 480) * 2];
        let peak = around.iter().step_by(2).fold(0.0f32, |m, x| m.max(x.abs()));
        assert!(peak < 0.35, "dry signal leaked at the cut: peak {peak}");
        // And the transition is smooth: no step bigger than the signal's own.
        let inside = max_step(&out[(cut - 4_800) * 2..(cut - 480) * 2]);
        assert!(max_step(around) <= inside * 1.5, "click at the cut");
    }

    #[test]
    fn touching_sections_with_equal_effects_merge() {
        let b = source(48_000);
        let req = |start, end| SectionRequest {
            start: Millis::new(start),
            end: Millis::new(end),
            high_pass_hz: Some(200.0),
            noise_gate_db: Some(-30.0),
        };
        let split = EffectSections::new(&[req(300, 600), req(100, 300)], &b).unwrap();
        let whole = EffectSections::new(&[req(100, 600)], &b).unwrap();
        assert_eq!(split, whole);
    }
}
