//! In-memory audio representation.
//!
//! Layout: **interleaved `f32`**, nominal range [-1.0, 1.0]. Frame `f`,
//! channel `c` lives at `samples[f * channels + c]`.

use crate::edit::settings::SourceRange;
use crate::units::{Channels, Frames, Millis, SampleRate};

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioBuffer {
    samples: Vec<f32>,
    channels: Channels,
    rate: SampleRate,
}

impl AudioBuffer {
    /// `samples.len()` must be a whole number of frames. That is an internal
    /// invariant (the decoder guarantees it), so it is asserted, not returned.
    pub fn new(samples: Vec<f32>, channels: Channels, rate: SampleRate) -> Self {
        assert_eq!(
            samples.len() % channels.count(),
            0,
            "interleaved sample count must be a whole number of frames"
        );
        Self {
            samples,
            channels,
            rate,
        }
    }

    pub fn channels(&self) -> Channels {
        self.channels
    }

    pub fn rate(&self) -> SampleRate {
        self.rate
    }

    pub fn frames(&self) -> Frames {
        Frames::new(self.samples.len() / self.channels.count())
    }

    /// Rounded down, so it always maps to a frame inside the buffer.
    pub fn duration(&self) -> Millis {
        self.rate.duration_of(self.frames())
    }

    /// All samples. Production code reads through [`Self::samples_in`], so a
    /// trim can't be bypassed; tests inspect whole buffers.
    #[cfg(test)]
    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// The interleaved samples of `range`. A [`SourceRange`] is only built
    /// against this buffer's length, so it is always in bounds.
    pub fn samples_in(&self, range: SourceRange) -> &[f32] {
        let ch = self.channels.count();
        &self.samples[range.start().get() * ch..range.end().get() * ch]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rate(hz: u32) -> SampleRate {
        SampleRate::new(hz).unwrap()
    }

    #[test]
    fn stereo_frames_and_duration() {
        // 16 stereo frames at 8 kHz = 2 ms.
        let b = AudioBuffer::new(vec![0.0; 32], Channels::Stereo, rate(8_000));
        assert_eq!(b.frames(), Frames::new(16));
        assert_eq!(b.duration(), Millis::new(2));
    }

    #[test]
    fn samples_in_range() {
        let b = AudioBuffer::new(
            (0..32).map(|i| i as f32).collect(),
            Channels::Stereo,
            rate(8_000),
        );
        let r = SourceRange::new(Millis::new(1), Millis::new(2), &b).unwrap();
        // frames 8..16, stereo
        assert_eq!(
            b.samples_in(r),
            &(16..32).map(|i| i as f32).collect::<Vec<_>>()[..]
        );
    }

    #[test]
    #[should_panic(expected = "whole number of frames")]
    fn rejects_partial_frames() {
        AudioBuffer::new(vec![0.0; 3], Channels::Stereo, rate(8_000));
    }
}
