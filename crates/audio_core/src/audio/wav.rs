//! WAV input validation.
//!
//! Supported input: PCM integer at 8, 16, 24 or 32 bits, or IEEE float at
//! 32 bits, mono or stereo. WAVE_FORMAT_EXTENSIBLE headers are accepted.
//! Everything is checked from the header *before* any sample is decoded, so
//! oversize files are rejected without allocating. The one exception is a
//! read of the last declared frame, which catches truncated files.

use crate::error::AudioError;
use crate::limits;

/// Validated header facts about a WAV file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WavHeader {
    pub sample_rate_hz: u32,
    pub channels: u16,
    pub frames: u64,
}

impl WavHeader {
    /// Duration in whole milliseconds, rounded **down**. Because it rounds
    /// down, `duration_ms` always maps to a frame index inside the file.
    pub fn duration_ms(&self) -> u64 {
        self.frames * 1000 / u64::from(self.sample_rate_hz)
    }
}

pub(crate) fn read_header(path: &str) -> Result<WavHeader, AudioError> {
    let mut reader = hound::WavReader::open(path).map_err(|e| AudioError::from_read(e, path))?;
    let spec = reader.spec();

    match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, 8 | 16 | 24 | 32) | (hound::SampleFormat::Float, 32) => {}
        (fmt, bits) => {
            return Err(AudioError::UnsupportedFormat {
                detail: format!("{fmt:?} {bits}-bit samples"),
            });
        }
    }

    if !(limits::MIN_CHANNELS..=limits::MAX_CHANNELS).contains(&spec.channels) {
        return Err(AudioError::UnsupportedChannelCount {
            detail: format!("{} channels (mono or stereo only)", spec.channels),
        });
    }

    if !(limits::MIN_SAMPLE_RATE_HZ..=limits::MAX_SAMPLE_RATE_HZ).contains(&spec.sample_rate) {
        return Err(AudioError::UnsupportedFormat {
            detail: format!("sample rate {} Hz", spec.sample_rate),
        });
    }

    // hound's `duration()` is the frame count from the data-chunk header.
    let header = WavHeader {
        sample_rate_hz: spec.sample_rate,
        channels: spec.channels,
        frames: u64::from(reader.duration()),
    };

    if header.frames == 0 {
        return Err(AudioError::InvalidAudioData {
            detail: "file contains no audio frames".into(),
        });
    }

    let max_frames = limits::MAX_DURATION_SECONDS * u64::from(spec.sample_rate);
    if header.frames > max_frames {
        return Err(AudioError::DurationLimitExceeded {
            detail: format!(
                "{} ms exceeds the {} s limit",
                header.duration_ms(),
                limits::MAX_DURATION_SECONDS
            ),
        });
    }

    ensure_last_frame_present(&mut reader, header.frames)?;

    Ok(header)
}

/// Rejects files whose data chunk is shorter than its header declares,
/// for example an interrupted download. Without this check the header's
/// frame count would be reported for audio that does not exist.
///
/// This seeks to the last declared frame and reads it. hound computes the
/// byte offset itself, so 24-bit-in-32 and other container layouts are
/// handled without duplicating its block-size logic.
fn ensure_last_frame_present<R: std::io::Read + std::io::Seek>(
    reader: &mut hound::WavReader<R>,
    frames: u64,
) -> Result<(), AudioError> {
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    // Frame counts are bounded by the duration limit, which is far below u32::MAX.
    let last = u32::try_from(frames - 1).expect("frame count bounded by duration limit");

    let truncated = || AudioError::InvalidAudioData {
        detail: format!(
            "data chunk shorter than the {frames} frames its header declares (truncated file?)"
        ),
    };

    reader.seek(last).map_err(|_| truncated())?;
    let complete = match spec.sample_format {
        hound::SampleFormat::Float => {
            reader
                .samples::<f32>()
                .take(channels)
                .filter(Result::is_ok)
                .count()
                == channels
        }
        hound::SampleFormat::Int => {
            reader
                .samples::<i32>()
                .take(channels)
                .filter(Result::is_ok)
                .count()
                == channels
        }
    };
    if complete { Ok(()) } else { Err(truncated()) }
}
