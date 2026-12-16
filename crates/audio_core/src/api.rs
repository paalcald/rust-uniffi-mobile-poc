//! UniFFI-facing facade. This is the only module that defines exported
//! objects, records and functions. It translates between public types and the
//! internal Rust types.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::audio::buffer::AudioBuffer;
use crate::audio::wav::{self, Encoding, PcmBits};
use crate::audio::waveform;
use crate::edit::settings::{EditSettings, EffectSections, SectionRequest, SourceRange};
use crate::error::AudioError;
use crate::render::{self, Flow, OnProgress};
use crate::units::Millis;

/// Version of the Rust core, so the apps can confirm which library they loaded.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
}

/// The largest source file worth staging before calling
/// [`AudioTrack::load`]. Apps can stop copying a picked document once it
/// exceeds this. Every platform gets the same limit from one definition.
#[uniffi::export]
pub fn max_input_file_bytes() -> u64 {
    crate::limits::MAX_INPUT_FILE_BYTES
}

/// The most sections [`AudioTrack::set_effect_sections`] accepts. Apps can
/// stop the user from cutting further instead of failing the render.
#[uniffi::export]
pub fn max_effect_sections() -> u32 {
    crate::limits::MAX_EFFECT_SECTIONS as u32
}

/// Metadata of a loaded source track.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct TrackInfo {
    /// Duration in whole milliseconds, rounded down.
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u8,
    /// Frames, where one frame is one sample for each channel.
    pub frame_count: u64,
    /// Bit depth of the source file (8, 16, 24 or 32).
    pub bits_per_sample: u8,
    /// True for IEEE float sources (32-bit), false for integer PCM.
    pub is_float: bool,
}

/// Output sample format for [`AudioTrack::render_to_file`]. All are PCM WAV
/// without dither.
#[derive(Debug, Clone, Copy, PartialEq, Eq, uniffi::Enum)]
pub enum OutputFormat {
    /// Keeps the source resolution: 8/16-bit sources give 16-bit output, and
    /// 24/32-bit integer or float sources give 24-bit output.
    MatchSource,
    Pcm16,
    Pcm24,
}

/// Result of a render.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct RenderInfo {
    pub output_path: String,
    /// Duration in whole milliseconds, rounded down.
    pub duration_ms: u64,
    pub sample_rate_hz: u32,
    pub channels: u8,
    pub frame_count: u64,
    /// Bit depth actually written (16 or 24).
    pub bits_per_sample: u8,
    /// Samples outside [-1.0, 1.0] that were clamped on export. 0 means no clipping.
    pub clipped_samples: u64,
}

/// Effects applied to one section of the source, `[start_ms, end_ms)` on the
/// source timeline (the same millisecond rules as
/// [`AudioTrack::set_trim`]). A section with neither effect changes nothing.
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct EffectSection {
    pub start_ms: u64,
    pub end_ms: u64,
    #[uniffi(default = None)]
    pub high_pass: Option<HighPassSettings>,
    #[uniffi(default = None)]
    pub noise_gate: Option<NoiseGateSettings>,
}

/// A min/max summary of the source for drawing: `mins[i]` and `maxs[i]` are
/// the extremes of bucket `i`, over all channels, within [-1.0, 1.0].
/// Buckets split the track into equal consecutive frame ranges.
#[derive(Debug, Clone, PartialEq, uniffi::Record)]
pub struct Waveform {
    pub mins: Vec<f32>,
    pub maxs: Vec<f32>,
}

/// Second-order Butterworth high-pass filter (12 dB/octave).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct HighPassSettings {
    /// Cutoff (-3 dB point) in Hz, from 20 Hz to the lower of 20 kHz and
    /// 0.45 × the sample rate.
    pub cutoff_hz: f32,
}

/// Noise gate with fixed internal timing (1 ms attack, 50 ms hold, 100 ms
/// release, -60 dB floor, stereo-linked).
#[derive(Debug, Clone, Copy, PartialEq, uniffi::Record)]
pub struct NoiseGateSettings {
    /// Level in dBFS below which audio is attenuated, from -96 to 0.
    pub threshold_db: f32,
}

/// A single source track and its edit settings.
///
/// The decoded source is owned by Rust and never crosses the FFI boundary.
/// Edits are non-destructive: they describe what to render, and the source
/// file is never written to.
///
/// **Threading:** calls are synchronous and do file I/O and DSP, so call them
/// from a background thread (Kotlin: `Dispatchers.IO`). Settings are guarded
/// by a mutex. A render uses a snapshot of the settings taken when it starts,
/// so concurrent setter calls never affect a render in progress.
#[derive(Debug, uniffi::Object)]
pub struct AudioTrack {
    source: AudioBuffer,
    encoding: Encoding,
    /// Canonical path and file identity of the loaded file, used to refuse
    /// overwriting it.
    source_path: PathBuf,
    source_id: Option<FileId>,
    settings: Mutex<EditSettings>,
}

#[uniffi::export]
impl AudioTrack {
    /// Opens a WAV file, validates it against the PoC limits and decodes it
    /// into memory. The file is not touched afterwards.
    #[uniffi::constructor]
    pub fn load(path: String) -> Result<Arc<Self>, AudioError> {
        let (source, encoding) = wav::read(&path)?;
        let source_path = std::fs::canonicalize(&path).unwrap_or_else(|_| PathBuf::from(&path));
        let source_id = file_id(Path::new(&path));
        Ok(Arc::new(Self {
            source,
            encoding,
            source_path,
            source_id,
            settings: Mutex::default(),
        }))
    }

    pub fn info(&self) -> TrackInfo {
        TrackInfo {
            duration_ms: self.source.duration().get(),
            sample_rate_hz: self.source.rate().hz(),
            channels: self.source.channels().count() as u8,
            frame_count: self.source.frames().get() as u64,
            // Validation guarantees 8..=32.
            bits_per_sample: self.encoding.bits as u8,
            is_float: self.encoding.float,
        }
    }

    /// Selects `[start_ms, end_ms)` of the source. `end_ms` equal to
    /// `info().duration_ms` means "to the very end", including the
    /// sub-millisecond tail. On error the previous trim is kept.
    pub fn set_trim(&self, start_ms: u64, end_ms: u64) -> Result<(), AudioError> {
        let trim = SourceRange::new(Millis::new(start_ms), Millis::new(end_ms), &self.source)?;
        self.settings().trim = Some(trim);
        Ok(())
    }

    /// Removes the trim, so the whole track is rendered.
    pub fn clear_trim(&self) {
        self.settings().trim = None;
    }

    /// Replaces all effect sections. Sections may be given in any order and
    /// may touch, but not overlap. An empty list removes every effect. They
    /// apply on the source timeline, independently of the trim, with a short
    /// crossfade at each edge so switching an effect on or off never clicks.
    /// Every section is validated (range within the track, filter settings)
    /// and any problem is `InvalidFilterSettings`. On error the previous
    /// sections are kept.
    pub fn set_effect_sections(&self, sections: Vec<EffectSection>) -> Result<(), AudioError> {
        let requests: Vec<SectionRequest> = sections
            .iter()
            .map(|s| SectionRequest {
                start: Millis::new(s.start_ms),
                end: Millis::new(s.end_ms),
                high_pass_hz: s.high_pass.map(|h| h.cutoff_hz),
                noise_gate_db: s.noise_gate.map(|g| g.threshold_db),
            })
            .collect();
        let effects = EffectSections::new(&requests, &self.source)?;
        self.settings().effects = effects;
        Ok(())
    }

    /// A waveform summary of the whole source in `buckets` buckets, for
    /// drawing (typically one per horizontal pixel). Only these peaks cross
    /// the boundary, never the samples. The count is clamped to
    /// 1 ..= 8192 and to the frame count, so any request succeeds.
    pub fn waveform(&self, buckets: u32) -> Waveform {
        let p = waveform::peaks(&self.source, buckets);
        Waveform {
            mins: p.mins,
            maxs: p.maxs,
        }
    }

    /// Renders the current edit to a new PCM WAV in `format` at
    /// `output_path`, replacing any existing file there except the source
    /// itself. The parent directory must exist. Blocks until done.
    pub fn render_to_file(
        &self,
        output_path: String,
        format: OutputFormat,
    ) -> Result<RenderInfo, AudioError> {
        self.render_with_progress(output_path, format, &mut |_, _| Flow::Continue)
    }
}

impl AudioTrack {
    /// The render behind every public render API (synchronous, async or
    /// event loop). `on_progress` runs after each chunk with (frames done,
    /// total frames) and can cancel the render.
    pub(crate) fn render_with_progress(
        &self,
        output_path: String,
        format: OutputFormat,
        on_progress: OnProgress<'_>,
    ) -> Result<RenderInfo, AudioError> {
        let output = Path::new(&output_path);
        if self.is_source(output) {
            return Err(AudioError::OutputWriteFailed {
                detail: format!("{output_path}: refusing to overwrite the source file"),
            });
        }
        let snapshot = self.settings().clone();
        let bits = match format {
            OutputFormat::MatchSource => PcmBits::matching(self.encoding),
            OutputFormat::Pcm16 => PcmBits::Sixteen,
            OutputFormat::Pcm24 => PcmBits::TwentyFour,
        };
        let r = render::render_to_file(&self.source, &snapshot, output, bits, on_progress)?;
        Ok(RenderInfo {
            output_path,
            duration_ms: r.duration.get(),
            sample_rate_hz: self.source.rate().hz(),
            channels: self.source.channels().count() as u8,
            frame_count: r.frames.get() as u64,
            bits_per_sample: r.bits.bits() as u8,
            clipped_samples: r.clipped_samples,
        })
    }

    /// Settings hold plain data with no invariants that a panic could break
    /// halfway, so a poisoned lock is safe to recover.
    fn settings(&self) -> MutexGuard<'_, EditSettings> {
        self.settings.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// True if `output` names the loaded source file. File identity
    /// (device + inode) catches every spelling of the same file: symlinks,
    /// `..`, hard links, and different case on case-insensitive filesystems.
    /// The canonical-path comparison covers platforms without inode numbers.
    fn is_source(&self, output: &Path) -> bool {
        if self.source_id.is_some() && self.source_id == file_id(output) {
            return true;
        }
        if let Ok(c) = std::fs::canonicalize(output) {
            return c == self.source_path;
        }
        match (output.parent(), output.file_name()) {
            (Some(dir), Some(name)) => {
                let dir = if dir.as_os_str().is_empty() {
                    Path::new(".")
                } else {
                    dir
                };
                std::fs::canonicalize(dir).is_ok_and(|d| d.join(name) == self.source_path)
            }
            _ => false,
        }
    }
}

/// (device, inode) of an existing file, following symlinks.
type FileId = (u64, u64);

#[cfg(unix)]
fn file_id(path: &Path) -> Option<FileId> {
    use std::os::unix::fs::MetadataExt;
    std::fs::metadata(path).ok().map(|m| (m.dev(), m.ino()))
}

#[cfg(not(unix))]
fn file_id(_path: &Path) -> Option<FileId> {
    None
}
