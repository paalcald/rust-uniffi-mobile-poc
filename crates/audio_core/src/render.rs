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
use crate::edit::settings::EditSettings;
use crate::error::AudioError;

const CHUNK_FRAMES: usize = 4096;

/// Facts about a rendered file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rendered {
    pub frames: usize,
    pub duration_ms: u64,
    pub clipped_samples: u64,
}

/// Renders the edit into a new WAV at `output`. The source is never modified.
pub(crate) fn render_to_file(
    source: &AudioBuffer,
    settings: &EditSettings,
    output: &Path,
    bits: PcmBits,
) -> Result<Rendered, AudioError> {
    let ch = usize::from(source.channels());
    let rate = source.sample_rate_hz();
    let (start, end) = settings
        .trim
        .map_or((0, source.frames()), |t| (t.start, t.end));
    let input = &source.samples()[start * ch..end * ch];

    let mut high_pass = settings.high_pass_hz.map(|hz| HighPass::new(hz, rate, ch));
    let mut gate = settings
        .noise_gate_db
        .map(|db| NoiseGate::new(db, rate, ch));

    let mut writer = PcmWriter::create(output, source.channels(), rate, bits)?;
    let mut chunk = vec![0.0f32; CHUNK_FRAMES * ch];
    for src in input.chunks(CHUNK_FRAMES * ch) {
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

    let frames = end - start;
    Ok(Rendered {
        frames,
        duration_ms: frames as u64 * 1000 / u64::from(rate),
        clipped_samples,
    })
}
