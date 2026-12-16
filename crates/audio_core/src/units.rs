//! Units the audio code mixes: time in milliseconds, positions and lengths
//! in frames, sample rates and channel layouts. Each is a distinct type, so
//! passing milliseconds where frames are expected is a compile error. The
//! conversions between them live here, as [`SampleRate`] methods, and nowhere
//! else.
//!
//! The validated types ([`SampleRate`], [`Channels`]) can only be built
//! through checking constructors, so holding one proves it is in range.

use crate::error::AudioError;
use crate::limits;

/// A time on the source timeline, in whole milliseconds. This is the
/// resolution of the public API.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Millis(u64);

impl Millis {
    pub const fn new(ms: u64) -> Self {
        Self(ms)
    }

    pub const fn get(self) -> u64 {
        self.0
    }
}

impl std::fmt::Display for Millis {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{} ms", self.0)
    }
}

/// A position or a length in frames (one sample per channel). Never a count
/// of interleaved samples: use [`Channels::samples_in`] for that.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct Frames(usize);

impl Frames {
    pub const ZERO: Frames = Frames(0);

    pub const fn new(frames: usize) -> Self {
        Self(frames)
    }

    pub const fn get(self) -> usize {
        self.0
    }

    /// Distance from `start` to `self`. `None` if `start` is later.
    pub fn since(self, start: Frames) -> Option<Frames> {
        self.0.checked_sub(start.0).map(Frames)
    }
}

/// A sample rate within [`limits::MIN_SAMPLE_RATE_HZ`] ..=
/// [`limits::MAX_SAMPLE_RATE_HZ`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SampleRate(u32);

impl SampleRate {
    pub fn new(hz: u32) -> Result<Self, AudioError> {
        if (limits::MIN_SAMPLE_RATE_HZ..=limits::MAX_SAMPLE_RATE_HZ).contains(&hz) {
            Ok(Self(hz))
        } else {
            Err(AudioError::UnsupportedFormat {
                detail: format!(
                    "sample rate {hz} Hz (supported: {}–{} Hz)",
                    limits::MIN_SAMPLE_RATE_HZ,
                    limits::MAX_SAMPLE_RATE_HZ
                ),
            })
        }
    }

    pub const fn hz(self) -> u32 {
        self.0
    }

    /// The frame at `t`, rounded down: `floor(ms × rate / 1000)`.
    pub fn frame_at(self, t: Millis) -> Frames {
        // u128: no overflow for any u64 millisecond value.
        let f = u128::from(t.get()) * u128::from(self.0) / 1000;
        Frames(usize::try_from(f).unwrap_or(usize::MAX))
    }

    /// The duration of `n` frames, rounded down to whole milliseconds.
    pub fn duration_of(self, n: Frames) -> Millis {
        Millis(n.get() as u64 * 1000 / u64::from(self.0))
    }

    /// Frames in `seconds`, fractional. Used for DSP time constants.
    pub fn frames_in_seconds(self, seconds: f64) -> f64 {
        seconds * f64::from(self.0)
    }
}

/// The supported channel layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Channels {
    Mono,
    Stereo,
}

impl Channels {
    /// Largest layout. Fixed-size per-channel DSP state uses this.
    pub const MAX: usize = 2;

    pub fn new(count: u16) -> Result<Self, AudioError> {
        match count {
            1 => Ok(Channels::Mono),
            2 => Ok(Channels::Stereo),
            n => Err(AudioError::UnsupportedChannelCount {
                detail: format!("{n} channels (mono or stereo only)"),
            }),
        }
    }

    pub const fn count(self) -> usize {
        match self {
            Channels::Mono => 1,
            Channels::Stereo => 2,
        }
    }

    /// As stored in WAV headers.
    pub const fn as_u16(self) -> u16 {
        self.count() as u16
    }

    /// Interleaved samples in `n` frames.
    pub const fn samples_in(self, n: Frames) -> usize {
        n.get() * self.count()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sample_rate_range() {
        assert!(SampleRate::new(8_000).is_ok());
        assert!(SampleRate::new(192_000).is_ok());
        assert!(matches!(
            SampleRate::new(7_999),
            Err(AudioError::UnsupportedFormat { .. })
        ));
        assert!(SampleRate::new(192_001).is_err());
    }

    #[test]
    fn millis_frames_round_trip_rounds_down() {
        let r = SampleRate::new(44_100).unwrap();
        assert_eq!(r.frame_at(Millis::new(1)), Frames::new(44)); // 44.1
        assert_eq!(r.frame_at(Millis::new(1_000)), Frames::new(44_100));
        assert_eq!(r.duration_of(Frames::new(44_144)), Millis::new(1_000)); // 1000.997
        // Saturates instead of overflowing.
        assert_eq!(r.frame_at(Millis::new(u64::MAX)), Frames::new(usize::MAX));
    }

    #[test]
    fn channel_layouts() {
        assert_eq!(Channels::new(1).unwrap(), Channels::Mono);
        assert_eq!(Channels::new(2).unwrap().samples_in(Frames::new(10)), 20);
        assert!(matches!(
            Channels::new(0),
            Err(AudioError::UnsupportedChannelCount { .. })
        ));
        assert!(Channels::new(3).is_err());
    }

    #[test]
    fn frames_since() {
        assert_eq!(Frames::new(10).since(Frames::new(4)), Some(Frames::new(6)));
        assert_eq!(Frames::new(4).since(Frames::new(10)), None);
    }
}
