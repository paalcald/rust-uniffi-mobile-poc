//! In-memory audio representation.
//!
//! Layout: **interleaved `f32`**, nominal range [-1.0, 1.0]. Frame `f`,
//! channel `c` lives at `samples[f * channels + c]`. One frame is one sample
//! for each channel.

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct AudioBuffer {
    samples: Vec<f32>,
    channels: u16,
    sample_rate_hz: u32,
}

impl AudioBuffer {
    /// `samples.len()` must be a multiple of `channels`.
    pub fn new(samples: Vec<f32>, channels: u16, sample_rate_hz: u32) -> Self {
        assert!(channels > 0, "channel count must be positive");
        assert_eq!(
            samples.len() % usize::from(channels),
            0,
            "interleaved sample count must be a whole number of frames"
        );
        Self {
            samples,
            channels,
            sample_rate_hz,
        }
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn sample_rate_hz(&self) -> u32 {
        self.sample_rate_hz
    }

    pub fn frames(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    pub fn samples(&self) -> &[f32] {
        &self.samples
    }

    /// Duration in whole milliseconds, rounded **down**, so `duration_ms`
    /// always maps to a frame index inside the buffer.
    pub fn duration_ms(&self) -> u64 {
        self.frames() as u64 * 1000 / u64::from(self.sample_rate_hz)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stereo_frames() {
        // frames: (0,10) (1,11) (2,12)
        let b = AudioBuffer::new(vec![0.0, 10.0, 1.0, 11.0, 2.0, 12.0], 2, 1000);
        assert_eq!(b.frames(), 3);
        assert_eq!(b.duration_ms(), 3);
    }

    #[test]
    #[should_panic(expected = "whole number of frames")]
    fn rejects_partial_frames() {
        AudioBuffer::new(vec![0.0; 3], 2, 1000);
    }
}
