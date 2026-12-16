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

/// Facts about a rendered file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub frames: Frames,
    pub duration: Millis,
    pub bits: PcmBits,
    pub clipped_samples: u64,
}

/// Renders the edit into a new WAV at `output`. The source is never modified.
pub(crate) fn render_to_file(
    source: &AudioBuffer,
    settings: &EditSettings,
    output: &Path,
    bits: PcmBits,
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
    }
    let clipped_samples = writer.finish()?;

    Ok(Rendered {
        frames: range.len(),
        duration: rate.duration_of(range.len()),
        bits,
        clipped_samples,
    })
}
