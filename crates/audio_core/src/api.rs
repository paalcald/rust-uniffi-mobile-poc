//! UniFFI-facing facade. This is the only module that defines exported
//! objects, records and functions. It translates between public types and the
//! internal Rust types.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard};

use crate::audio::buffer::AudioBuffer;
use crate::audio::wav::{self, Encoding, PcmBits};
use crate::dsp::{high_pass::Cutoff, noise_gate::Threshold};
use crate::edit::settings::{EditSettings, TrimRange};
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
        let trim = TrimRange::new(Millis::new(start_ms), Millis::new(end_ms), &self.source)?;
        self.settings().trim = Some(trim);
        Ok(())
    }

    /// Removes the trim, so the whole track is rendered.
    pub fn clear_trim(&self) {
        self.settings().trim = None;
    }

    /// Enables (`Some`) or disables (`None`) the high-pass filter. On error
    /// the previous setting is kept.
    pub fn set_high_pass(&self, settings: Option<HighPassSettings>) -> Result<(), AudioError> {
        let cutoff = settings
            .map(|s| Cutoff::new(s.cutoff_hz, self.source.rate()))
            .transpose()?;
        self.settings().high_pass = cutoff;
        Ok(())
    }

    /// Enables (`Some`) or disables (`None`) the noise gate. On error the
    /// previous setting is kept.
    pub fn set_noise_gate(&self, settings: Option<NoiseGateSettings>) -> Result<(), AudioError> {
        let threshold = settings
            .map(|s| Threshold::new(s.threshold_db))
            .transpose()?;
        self.settings().noise_gate = threshold;
        Ok(())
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
        let snapshot = *self.settings();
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
