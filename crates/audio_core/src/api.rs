//! UniFFI-facing facade. This is the only module that defines exported
//! objects, records and functions. It translates between public types and the
//! internal Rust types.

use std::sync::Arc;

use crate::audio::wav;
use crate::error::AudioError;

/// Version of the Rust core, so the apps can confirm which library they loaded.
#[uniffi::export]
pub fn core_version() -> String {
    env!("CARGO_PKG_VERSION").to_owned()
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
}

/// A single source track plus, in later milestones, its edit settings.
///
/// Calls are synchronous and do file I/O. Call them from a background
/// thread (Kotlin: `Dispatchers.IO`), never from the UI thread.
#[derive(Debug, uniffi::Object)]
pub struct AudioTrack {
    info: TrackInfo,
    #[allow(dead_code)] // decoded in Milestone 2
    source_path: String,
}

#[uniffi::export]
impl AudioTrack {
    /// Opens a WAV file and validates its header against the PoC limits.
    ///
    /// Milestone 1 reads only the header. Sample decoding comes in Milestone 2.
    #[uniffi::constructor]
    pub fn load(path: String) -> Result<Arc<Self>, AudioError> {
        let header = wav::read_header(&path)?;
        Ok(Arc::new(Self {
            info: TrackInfo {
                duration_ms: header.duration_ms(),
                sample_rate_hz: header.sample_rate_hz,
                // Header validation guarantees 1..=2 channels.
                channels: header.channels as u8,
                frame_count: header.frames,
            },
            source_path: path,
        }))
    }

    pub fn info(&self) -> TrackInfo {
        self.info.clone()
    }
}
