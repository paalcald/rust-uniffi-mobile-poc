use thiserror::Error;

/// Stable error contract exposed to Kotlin and Swift.
///
/// The variant identifies the error category, which callers can match on.
/// `detail` is human-readable diagnostic text. Do not parse it.
#[derive(Debug, Error, uniffi::Error, PartialEq, Eq)]
pub enum AudioError {
    #[error("file not found: {detail}")]
    FileNotFound { detail: String },
    #[error("unsupported format: {detail}")]
    UnsupportedFormat { detail: String },
    #[error("invalid audio data: {detail}")]
    InvalidAudioData { detail: String },
    #[error("duration limit exceeded: {detail}")]
    DurationLimitExceeded { detail: String },
    #[error("unsupported channel count: {detail}")]
    UnsupportedChannelCount { detail: String },
    #[error("invalid trim range: {detail}")]
    InvalidTrimRange { detail: String },
    #[error("invalid filter settings: {detail}")]
    InvalidFilterSettings { detail: String },
    #[error("output write failed: {detail}")]
    OutputWriteFailed { detail: String },
    /// The caller cancelled the operation. No output file was written.
    #[error("cancelled: {detail}")]
    Cancelled { detail: String },
}

impl AudioError {
    /// Maps a `hound` decoding error to a public category.
    pub(crate) fn from_read(err: hound::Error, path: &str) -> Self {
        use std::io::ErrorKind;
        match err {
            hound::Error::IoError(e) if e.kind() == ErrorKind::NotFound => {
                AudioError::FileNotFound {
                    detail: path.to_owned(),
                }
            }
            hound::Error::IoError(e) => AudioError::InvalidAudioData {
                detail: format!("{path}: {e}"),
            },
            hound::Error::Unsupported => AudioError::UnsupportedFormat {
                detail: format!("{path}: WAV feature not supported"),
            },
            other => AudioError::InvalidAudioData {
                detail: format!("{path}: {other}"),
            },
        }
    }
}
