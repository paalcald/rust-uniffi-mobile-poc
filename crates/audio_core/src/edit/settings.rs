//! The non-destructive edit description: what to render, never applied to
//! the source in place.
//!
//! Every field is a validated type, so a stored [`EditSettings`] can always
//! be rendered. Nothing is re-checked at render time.

use crate::audio::buffer::AudioBuffer;
use crate::dsp::high_pass::Cutoff;
use crate::dsp::noise_gate::Threshold;
use crate::error::AudioError;
use crate::units::{Frames, Millis};

/// A non-empty frame range `[start, end)` within one specific source.
/// It can only be built by [`TrimRange::new`] or [`TrimRange::whole`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrimRange {
    start: Frames,
    end: Frames,
}

impl TrimRange {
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

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct EditSettings {
    /// `None` means the whole track.
    pub trim: Option<TrimRange>,
    pub high_pass: Option<Cutoff>,
    pub noise_gate: Option<Threshold>,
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
        TrimRange::new(Millis::new(start), Millis::new(end), b)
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
        assert_eq!(TrimRange::whole(&b).len(), Frames::new(800));
        assert_eq!(
            TrimRange::new(Millis::new(10), Millis::new(20), &b)
                .unwrap()
                .len(),
            Frames::new(80)
        );
    }
}
