//! A compact min/max summary of a buffer, for drawing a waveform.
//!
//! Apps draw from a few thousand peaks instead of millions of samples, so
//! only this summary crosses the FFI boundary.

use super::buffer::AudioBuffer;
use crate::edit::settings::SourceRange;
use crate::limits;
use crate::units::Frames;

/// Per-bucket extremes over all channels, each within [-1.0, 1.0].
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Peaks {
    pub mins: Vec<f32>,
    pub maxs: Vec<f32>,
}

/// Splits the whole buffer into `buckets` contiguous, equal-as-possible
/// frame ranges and returns each range's lowest and highest sample.
///
/// The bucket count is clamped to 1 ..= [`limits::MAX_WAVEFORM_BUCKETS`] and
/// to the frame count, so every bucket holds at least one frame: asking for
/// a drawing size is never an error. Channels are combined (a stereo bucket
/// spans both channels' extremes). Float sources may exceed full scale;
/// values are clamped to [-1.0, 1.0], the range a drawing maps to its height.
pub(crate) fn peaks(source: &AudioBuffer, buckets: u32) -> Peaks {
    let frames = source.frames().get();
    // Loading guarantees at least one frame, so the range below is non-empty.
    let count = (buckets.clamp(1, limits::MAX_WAVEFORM_BUCKETS) as usize).min(frames);
    let channels = source.channels();
    let samples = source.samples_in(SourceRange::whole(source));
    // u64: bucket × frames can exceed u32 on 32-bit targets.
    let bound = |b: usize| Frames::new((b as u64 * frames as u64 / count as u64) as usize);
    let (mut mins, mut maxs) = (Vec::with_capacity(count), Vec::with_capacity(count));
    for b in 0..count {
        let (start, end) = (
            channels.samples_in(bound(b)),
            channels.samples_in(bound(b + 1)),
        );
        let (lo, hi) = samples[start..end]
            .iter()
            .fold((f32::INFINITY, f32::NEG_INFINITY), |(lo, hi), &s| {
                (lo.min(s), hi.max(s))
            });
        mins.push(lo.clamp(-1.0, 1.0));
        maxs.push(hi.clamp(-1.0, 1.0));
    }
    Peaks { mins, maxs }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{Channels, SampleRate};

    fn buffer(samples: Vec<f32>, channels: Channels) -> AudioBuffer {
        AudioBuffer::new(samples, channels, SampleRate::new(8_000).unwrap())
    }

    #[test]
    fn each_bucket_holds_its_range_extremes() {
        // 8 mono frames in 4 buckets of 2.
        let b = buffer(
            vec![0.1, -0.2, 0.5, 0.3, -0.9, -0.1, 0.0, 0.0],
            Channels::Mono,
        );
        let p = peaks(&b, 4);
        assert_eq!(p.mins, vec![-0.2, 0.3, -0.9, 0.0]);
        assert_eq!(p.maxs, vec![0.1, 0.5, -0.1, 0.0]);
    }

    #[test]
    fn uneven_split_covers_every_frame_once() {
        // 10 frames in 3 buckets: 3 + 3 + 4 frames. A spike in the last frame
        // must land in the last bucket.
        let mut s = vec![0.0; 10];
        s[9] = 0.7;
        let p = peaks(&buffer(s, Channels::Mono), 3);
        assert_eq!(p.maxs, vec![0.0, 0.0, 0.7]);
    }

    #[test]
    fn stereo_channels_are_combined() {
        // L carries the positive peak, R the negative one.
        let b = buffer(vec![0.8, 0.0, 0.0, -0.6], Channels::Stereo);
        let p = peaks(&b, 1);
        assert_eq!((p.mins, p.maxs), (vec![-0.6], vec![0.8]));
    }

    #[test]
    fn bucket_count_is_clamped_not_rejected() {
        let b = buffer(vec![0.25; 5], Channels::Mono);
        assert_eq!(peaks(&b, 0).mins.len(), 1, "at least one bucket");
        assert_eq!(peaks(&b, 1_000).mins.len(), 5, "at most one per frame");
        let long = buffer(vec![0.0; 20_000], Channels::Mono);
        assert_eq!(
            peaks(&long, u32::MAX).maxs.len(),
            limits::MAX_WAVEFORM_BUCKETS as usize
        );
    }

    #[test]
    fn values_beyond_full_scale_are_clamped() {
        let p = peaks(&buffer(vec![3.0, -2.0], Channels::Mono), 1);
        assert_eq!((p.mins, p.maxs), (vec![-1.0], vec![1.0]));
    }
}
