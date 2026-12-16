//! PoC guardrails. These are product-independent limits rather than
//! technical ceilings. Adjust them here.

/// Longest accepted input, in seconds.
pub const MAX_DURATION_SECONDS: u64 = 60;

/// Accepted channel counts (mono and stereo).
pub const MIN_CHANNELS: u16 = 1;
pub const MAX_CHANNELS: u16 = 2;

/// Accepted sample-rate range in Hz.
pub const MIN_SAMPLE_RATE_HZ: u32 = 8_000;
pub const MAX_SAMPLE_RATE_HZ: u32 = 192_000;
