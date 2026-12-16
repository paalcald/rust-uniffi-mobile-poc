//! Shared audio-processing core for the Android/iOS PoC.
//!
//! Only [`api`] and [`error`] are exported through UniFFI. Everything else is
//! ordinary Rust and stays invisible to the bindings.

mod api;
mod api_async;
mod audio;
mod dsp;
mod edit;
mod error;
pub mod limits;
mod render;
mod units;

pub use api::{
    AudioTrack, HighPassSettings, NoiseGateSettings, OutputFormat, RenderInfo, TrackInfo,
    core_version, max_input_file_bytes,
};
pub use api_async::RenderProgressListener;
pub use error::AudioError;

uniffi::setup_scaffolding!();
