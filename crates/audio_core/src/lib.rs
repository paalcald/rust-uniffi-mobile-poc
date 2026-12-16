//! Shared audio-processing core for the Android/iOS PoC.
//!
//! Only [`api`] and [`error`] are exported through UniFFI. Everything else is
//! ordinary Rust and stays invisible to the bindings.

mod api;
mod audio;
mod error;
pub mod limits;

pub use api::{AudioTrack, TrackInfo, core_version};
pub use error::AudioError;

uniffi::setup_scaffolding!();
