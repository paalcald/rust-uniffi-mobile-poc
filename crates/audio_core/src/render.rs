//! The single render path shared by preview and export.
//!
//! Fixed processing order: **trim → high-pass → noise gate → WAV export**
//! (16- or 24-bit PCM).
//! Filters start from zero state at the first trimmed frame. Audio before the
//! trim start does not influence the output.
//!
//! Rendering streams the trimmed region through the filters in fixed-size
//! chunks, so peak extra memory is one chunk (about 32 KiB), not a copy of
//! the track.

use std::path::Path;

use crate::audio::buffer::AudioBuffer;
use crate::audio::wav::{PcmBits, PcmWriter};
use crate::dsp::{high_pass::HighPass, noise_gate::NoiseGate};
use crate::edit::settings::{EditSettings, TrimRange};
use crate::error::AudioError;
use crate::units::{Frames, Millis};

const CHUNK_FRAMES: Frames = Frames::new(4096);

/// Whether a render goes on, as decided by its progress callback.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    Continue,
    /// Stop now. The partial output is discarded and the render returns
    /// [`AudioError::Cancelled`].
    Cancel,
}

/// Progress callback: called after every chunk with (frames done, total frames).
pub(crate) type OnProgress<'a> = &'a mut dyn FnMut(Frames, Frames) -> Flow;

/// Facts about a rendered file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub frames: Frames,
    pub duration: Millis,
    pub bits: PcmBits,
    pub clipped_samples: u64,
}

/// Renders the edit into a new WAV at `output`. The source is never modified.
///
/// `on_progress` runs after every 4,096-frame chunk (about every 0.1 ms of
/// work), so a cancellation takes effect within one chunk.
pub(crate) fn render_to_file(
    source: &AudioBuffer,
    settings: &EditSettings,
    output: &Path,
    bits: PcmBits,
    on_progress: OnProgress<'_>,
) -> Result<Rendered, AudioError> {
    let (channels, rate) = (source.channels(), source.rate());
    let range = settings.trim.unwrap_or_else(|| TrimRange::whole(source));

    let mut high_pass = settings.high_pass.map(|c| HighPass::new(c, channels));
    let mut gate = settings
        .noise_gate
        .map(|t| NoiseGate::new(t, rate, channels));

    let mut writer = PcmWriter::create(output, channels, rate, bits)?;
    let chunk_len = channels.samples_in(CHUNK_FRAMES);
    let mut chunk = vec![0.0f32; chunk_len];
    let total = range.len();
    let mut done = Frames::ZERO;
    for src in source.samples_in(range).chunks(chunk_len) {
        let buf = &mut chunk[..src.len()];
        buf.copy_from_slice(src);
        if let Some(hp) = &mut high_pass {
            hp.process(buf);
        }
        if let Some(g) = &mut gate {
            g.process(buf);
        }
        writer.write(buf)?;
        done = Frames::new(done.get() + src.len() / channels.count());
        if on_progress(done, total) == Flow::Cancel {
            // Dropping the writer deletes its temp file; the target is untouched.
            return Err(AudioError::Cancelled {
                detail: format!("after {} of {} frames", done.get(), total.get()),
            });
        }
    }
    let clipped_samples = writer.finish()?;

    Ok(Rendered {
        frames: range.len(),
        duration: rate.duration_of(range.len()),
        bits,
        clipped_samples,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::units::{Channels, SampleRate};

    fn source(frames: usize) -> AudioBuffer {
        AudioBuffer::new(
            vec![0.25; 2 * frames],
            Channels::Stereo,
            SampleRate::new(48_000).unwrap(),
        )
    }

    #[test]
    fn progress_is_monotonic_and_ends_at_total() {
        let dir = tempfile::tempdir().unwrap();
        let src = source(10_000); // 3 chunks: 4096 + 4096 + 1808
        let mut seen = Vec::new();
        let r = render_to_file(
            &src,
            &EditSettings::default(),
            &dir.path().join("o.wav"),
            PcmBits::Sixteen,
            &mut |d, t| {
                seen.push((d.get(), t.get()));
                Flow::Continue
            },
        )
        .unwrap();
        assert_eq!(seen, vec![(4096, 10_000), (8192, 10_000), (10_000, 10_000)]);
        assert_eq!(r.frames, Frames::new(10_000));
    }

    #[test]
    fn cancelling_leaves_no_output_and_keeps_an_existing_target() {
        let dir = tempfile::tempdir().unwrap();
        let out = dir.path().join("o.wav");
        std::fs::write(&out, b"previous").unwrap();
        let mut calls = 0;
        let err = render_to_file(
            &source(48_000),
            &EditSettings::default(),
            &out,
            PcmBits::TwentyFour,
            &mut |_, _| {
                calls += 1;
                if calls == 2 {
                    Flow::Cancel
                } else {
                    Flow::Continue
                }
            },
        )
        .unwrap_err();
        assert!(matches!(err, AudioError::Cancelled { .. }), "{err:?}");
        assert_eq!(calls, 2, "stops at the first Cancel");
        assert_eq!(std::fs::read(&out).unwrap(), b"previous");
        assert_eq!(
            std::fs::read_dir(dir.path()).unwrap().count(),
            1,
            "temp file left behind"
        );
    }
}
