//! The non-destructive edit description: what to render, never applied to
//! the source in place.
//!
//! Every field is a validated type, so a stored [`EditSettings`] can always
//! be rendered. Nothing is re-checked at render time.

use crate::audio::buffer::AudioBuffer;
use crate::dsp::high_pass::Cutoff;
use crate::dsp::noise_gate::Threshold;
use crate::error::AudioError;
use crate::limits;
use crate::units::{Frames, Millis};

/// A non-empty frame range `[start, end)` within one specific source: the
/// trim, or the span of an effect section. It can only be built by
/// [`SourceRange::new`] or [`SourceRange::whole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceRange {
    start: Frames,
    end: Frames,
}

impl SourceRange {
    /// Converts a millisecond request into frames of `source`.
    ///
    /// Rules:
    /// - `start < end <= source.duration()`, where the duration is rounded down.
    /// - Frame = `floor(ms × rate / 1000)`, and `end` is exclusive.
    /// - `end == source.duration()` means "to the end of the track". It maps
    ///   to the last frame, so the sub-millisecond tail that the duration
    ///   rounds away is not lost.
    /// - The result must contain at least one frame.
    pub fn new(start: Millis, end: Millis, source: &AudioBuffer) -> Result<Self, AudioError> {
        let invalid = |detail: String| AudioError::InvalidTrimRange { detail };
        let duration = source.duration();
        if start >= end {
            return Err(invalid(format!("start {start} must be before end {end}")));
        }
        if end > duration {
            return Err(invalid(format!(
                "end {end} is past the track end ({duration})"
            )));
        }
        let rate = source.rate();
        let start_f = rate.frame_at(start);
        let end_f = if end == duration {
            source.frames()
        } else {
            rate.frame_at(end)
        };
        if start_f >= end_f {
            return Err(invalid(format!("{start}–{end} contains no frames")));
        }
        Ok(Self {
            start: start_f,
            end: end_f,
        })
    }

    /// This range extended to `end`, which must not be before its start.
    fn until(self, end: Frames) -> Self {
        debug_assert!(end > self.start);
        Self {
            start: self.start,
            end,
        }
    }

    /// The whole of `source`. Loading guarantees at least one frame.
    pub fn whole(source: &AudioBuffer) -> Self {
        Self {
            start: Frames::ZERO,
            end: source.frames(),
        }
    }

    pub fn start(self) -> Frames {
        self.start
    }

    pub fn end(self) -> Frames {
        self.end
    }

    pub fn len(self) -> Frames {
        self.end
            .since(self.start)
            .expect("start < end by construction")
    }
}

/// The effects applied to one span of the source, in the fixed order
/// high-pass → noise gate. Built only by [`EffectSections::new`], so its
/// span lies within the source and its settings are valid.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct EffectSpan {
    pub range: SourceRange,
    pub high_pass: Option<Cutoff>,
    pub noise_gate: Option<Threshold>,
}

impl EffectSpan {
    /// True if the span changes nothing (no effect enabled).
    pub fn is_empty(&self) -> bool {
        self.high_pass.is_none() && self.noise_gate.is_none()
    }
}

/// An unchecked effect section, as requested through the API.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct SectionRequest {
    pub start: Millis,
    pub end: Millis,
    pub high_pass_hz: Option<f32>,
    pub noise_gate_db: Option<f32>,
}

/// Effect spans sorted by start, never overlapping (they may touch), at
/// most [`limits::MAX_EFFECT_SECTIONS`]. Holding one proves all of that, so
/// the renderer can assume at most one span is active at any frame.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EffectSections(Vec<EffectSpan>);

impl EffectSections {
    /// Validates every request against `source`, in any order. Errors are
    /// all `InvalidFilterSettings`, naming the section by its position in
    /// `requests`, so one setter reports one category.
    pub fn new(requests: &[SectionRequest], source: &AudioBuffer) -> Result<Self, AudioError> {
        let invalid = |detail: String| AudioError::InvalidFilterSettings { detail };
        if requests.len() > limits::MAX_EFFECT_SECTIONS {
            return Err(invalid(format!(
                "{} effect sections (at most {})",
                requests.len(),
                limits::MAX_EFFECT_SECTIONS
            )));
        }
        let mut spans = requests
            .iter()
            .enumerate()
            .map(|(i, r)| Self::span(r, source).map_err(|e| invalid(format!("section {i}: {e}"))))
            .collect::<Result<Vec<_>, _>>()?;
        spans.sort_by_key(|s| s.range.start());
        if let Some(w) = spans
            .windows(2)
            .find(|w| w[0].range.end() > w[1].range.start())
        {
            return Err(invalid(format!(
                "sections overlap at frames {}–{}",
                w[1].range.start().get(),
                w[0].range.end().get()
            )));
        }
        // Touching spans with the same effects are one span: a cut between
        // them changes nothing, so it must not cost a crossfade either.
        let mut merged: Vec<EffectSpan> = Vec::with_capacity(spans.len());
        for s in spans {
            match merged.last_mut() {
                Some(last)
                    if last.range.end() == s.range.start()
                        && last.high_pass == s.high_pass
                        && last.noise_gate == s.noise_gate =>
                {
                    last.range = last.range.until(s.range.end());
                }
                _ => merged.push(s),
            }
        }
        Ok(Self(merged))
    }

    /// One validated span. The error text is the reason without its
    /// category, so [`Self::new`] can prefix the section.
    fn span(r: &SectionRequest, source: &AudioBuffer) -> Result<EffectSpan, String> {
        let detail = |e: AudioError| match e {
            AudioError::InvalidTrimRange { detail }
            | AudioError::InvalidFilterSettings { detail } => detail,
            other => other.to_string(),
        };
        Ok(EffectSpan {
            range: SourceRange::new(r.start, r.end, source).map_err(detail)?,
            high_pass: r
                .high_pass_hz
                .map(|hz| Cutoff::new(hz, source.rate()))
                .transpose()
                .map_err(detail)?,
            noise_gate: r
                .noise_gate_db
                .map(Threshold::new)
                .transpose()
                .map_err(detail)?,
        })
    }

    /// The spans that change something, in source order.
    pub fn active(&self) -> impl Iterator<Item = &EffectSpan> {
        self.0.iter().filter(|s| !s.is_empty())
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EditSettings {
    /// `None` means the whole track.
    pub trim: Option<SourceRange>,
    /// Effects on the source timeline. The trim decides what is rendered;
    /// sections outside it have no effect.
    pub effects: EffectSections,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{Channels, SampleRate};

    fn mono(frames: usize, hz: u32) -> AudioBuffer {
        AudioBuffer::new(
            vec![0.0; frames],
            Channels::Mono,
            SampleRate::new(hz).unwrap(),
        )
    }

    fn range(start: u64, end: u64, b: &AudioBuffer) -> Result<(usize, usize), AudioError> {
        SourceRange::new(Millis::new(start), Millis::new(end), b)
            .map(|r| (r.start().get(), r.end().get()))
    }

    #[test]
    fn floors_both_ends() {
        // 44.1 kHz: 1 ms = 44.1 frames
        assert_eq!(range(1, 2, &mono(44_100, 44_100)).unwrap(), (44, 88));
    }

    #[test]
    fn end_equal_to_duration_includes_tail() {
        // 44_144 frames = 1000.997 ms, so the duration is 1000 ms.
        assert_eq!(range(0, 1000, &mono(44_144, 44_100)).unwrap(), (0, 44_144));
    }

    #[test]
    fn rejects_bad_ranges() {
        let b = mono(48_000, 48_000);
        for (s, e) in [(5, 5), (6, 5), (0, 1001), (u64::MAX - 1, u64::MAX)] {
            assert!(
                matches!(range(s, e, &b), Err(AudioError::InvalidTrimRange { .. })),
                "{s}-{e}"
            );
        }
    }

    #[test]
    fn whole_and_len() {
        let b = mono(800, 8_000);
        assert_eq!(SourceRange::whole(&b).len(), Frames::new(800));
        assert_eq!(
            SourceRange::new(Millis::new(10), Millis::new(20), &b)
                .unwrap()
                .len(),
            Frames::new(80)
        );
    }

    fn request(start: u64, end: u64) -> SectionRequest {
        SectionRequest {
            start: Millis::new(start),
            end: Millis::new(end),
            high_pass_hz: Some(100.0),
            noise_gate_db: None,
        }
    }

    #[test]
    fn effect_sections_are_sorted_and_may_touch() {
        let b = mono(8_000, 8_000);
        let other = SectionRequest {
            noise_gate_db: Some(-20.0),
            ..request(500, 900)
        };
        let s = EffectSections::new(&[other, request(0, 500)], &b).unwrap();
        let starts: Vec<usize> = s.active().map(|s| s.range.start().get()).collect();
        assert_eq!(starts, vec![0, 4_000]);
    }

    #[test]
    fn overlapping_or_invalid_sections_are_rejected() {
        let b = mono(8_000, 8_000);
        for bad in [
            vec![request(0, 500), request(499, 900)],
            vec![request(0, 1_001)],
            vec![request(10, 10)],
            vec![SectionRequest {
                high_pass_hz: Some(5_000.0), // above 0.45 × 8 kHz
                ..request(0, 10)
            }],
        ] {
            assert!(
                matches!(
                    EffectSections::new(&bad, &b),
                    Err(AudioError::InvalidFilterSettings { .. })
                ),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn sections_without_effects_are_not_active() {
        let b = mono(8_000, 8_000);
        let empty = SectionRequest {
            high_pass_hz: None,
            ..request(0, 10)
        };
        let s = EffectSections::new(&[empty], &b).unwrap();
        assert_eq!(s.active().count(), 0);
    }
}
