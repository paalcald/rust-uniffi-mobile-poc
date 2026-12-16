//! PoC guardrails. These are product-independent limits rather than
//! technical ceilings. Adjust them here.

/// Longest accepted input, in seconds.
pub const MAX_DURATION_SECONDS: u64 = 60;

/// Accepted sample-rate range in Hz.
pub const MIN_SAMPLE_RATE_HZ: u32 = 8_000;
pub const MAX_SAMPLE_RATE_HZ: u32 = 192_000;

/// Upper bound on decoded sample memory (interleaved `f32`), checked from the
/// header before allocating. 60 s of stereo 48 kHz needs about 22 MiB. Very
/// high sample rates are what can reach this budget (for example 192 kHz
/// stereo is limited to about 43 s).
pub const MAX_DECODED_BYTES: u64 = 64 * 1024 * 1024;

/// High-pass cutoff range. The upper bound is also capped at this fraction
/// of Nyquist, so the biquad stays well-conditioned at low sample rates.
pub const HIGH_PASS_MIN_HZ: f32 = 20.0;
pub const HIGH_PASS_MAX_HZ: f32 = 20_000.0;
pub const HIGH_PASS_MAX_NYQUIST_FRACTION: f32 = 0.9;

/// Noise-gate threshold range in dBFS. -96 dBFS is the 16-bit noise floor.
pub const NOISE_GATE_MIN_DB: f32 = -96.0;
pub const NOISE_GATE_MAX_DB: f32 = 0.0;

/// Most effect sections one track can hold. Sections never overlap, but
/// each active one also filters a 500 ms warm-up (`WARMUP_MS`) of
/// audio before it, so a render costs at most the clip plus this many
/// warm-ups (about 8.5 minutes of extra filtering at 1024). The cap keeps
/// a caller from making one render arbitrarily expensive.
pub const MAX_EFFECT_SECTIONS: usize = 1024;

/// Most buckets [`crate::AudioTrack::waveform`] returns: more than any
/// screen is wide in pixels, so a waveform never needs more.
pub const MAX_WAVEFORM_BUCKETS: u32 = 8_192;

/// Largest source *file* worth staging for [`crate::AudioTrack::load`]. A
/// stored sample is at most 4 bytes, the same as a decoded `f32`, so a valid
/// file's audio data never exceeds [`MAX_DECODED_BYTES`]. The extra 16 MiB
/// allows for non-audio chunks such as metadata or cover art. Apps use this
/// to stop copying oversized picks early; `load` still validates every file.
pub const MAX_INPUT_FILE_BYTES: u64 = MAX_DECODED_BYTES + 16 * 1024 * 1024;
