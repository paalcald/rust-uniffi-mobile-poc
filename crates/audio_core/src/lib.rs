//! Shared audio-processing core for the Android/iOS PoC.
//!
//! Only [`api`] and [`error`] are exported through UniFFI. Everything else is
//! ordinary Rust and stays invisible to the bindings.

mod api;
mod api_async;
mod audio;
mod dsp;
mod edit;
mod engine;
mod error;
pub mod limits;
mod render;
mod units;

pub use api::{
    AudioTrack, EffectSection, HighPassSettings, NoiseGateSettings, OutputFormat, RenderInfo,
    TrackInfo, Waveform, core_version, max_effect_sections, max_input_file_bytes,
};
pub use api_async::RenderProgressListener;
pub use engine::{AudioEngine, EngineError, JobId, RenderListener};
pub use error::AudioError;

uniffi::setup_scaffolding!();
