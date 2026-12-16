//! Non-destructive edit description: what to render, never applied to the
//! source in place.

/// Trim range in frames, already validated against a specific source.
/// `end` is exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct TrimFrames {
    pub start: usize,
    pub end: usize,
}

/// Every field is validated against the source when it is set, so a stored
/// `EditSettings` can always be rendered.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct EditSettings {
    /// `None` means the whole track.
    pub trim: Option<TrimFrames>,
    /// High-pass cutoff in Hz; `None` means disabled.
    pub high_pass_hz: Option<f32>,
    /// Noise-gate threshold in dBFS; `None` means disabled.
    pub noise_gate_db: Option<f32>,
}

/// Converts a millisecond trim request into frames.
///
/// Rules:
/// - `start_ms < end_ms <= duration_ms`, where `duration_ms` is the source
///   duration rounded down.
/// - Frame = `floor(ms × rate / 1000)`, and `end` is exclusive.
/// - `end_ms == duration_ms` means "to the end of the track". It maps to the
///   last frame, so the sub-millisecond tail that `duration_ms` rounds away
///   is not lost.
/// - The result must contain at least one frame.
pub(crate) fn trim_frames(
    start_ms: u64,
    end_ms: u64,
    sample_rate_hz: u32,
    total_frames: usize,
) -> Result<TrimFrames, String> {
    let rate = u64::from(sample_rate_hz);
    let duration_ms = total_frames as u64 * 1000 / rate;

    if start_ms >= end_ms {
        return Err(format!(
            "start {start_ms} ms must be before end {end_ms} ms"
        ));
    }
    if end_ms > duration_ms {
        return Err(format!(
            "end {end_ms} ms is past the track end ({duration_ms} ms)"
        ));
    }

    // Both values are ≤ duration_ms (≤ 60 000), so these products cannot overflow.
    let to_frame = |ms: u64| (ms * rate / 1000) as usize;
    let start = to_frame(start_ms);
    let end = if end_ms == duration_ms {
        total_frames
    } else {
        to_frame(end_ms)
    };

    if start >= end {
        return Err(format!("{start_ms}–{end_ms} ms contains no frames"));
    }
    Ok(TrimFrames { start, end })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn floors_both_ends() {
        // 44.1 kHz: 1 ms = 44.1 frames
        assert_eq!(
            trim_frames(1, 2, 44_100, 44_100),
            Ok(TrimFrames { start: 44, end: 88 })
        );
    }

    #[test]
    fn end_equal_to_duration_includes_tail() {
        // 44_144 frames = 1000.997 ms, so duration_ms = 1000
        assert_eq!(
            trim_frames(0, 1000, 44_100, 44_144),
            Ok(TrimFrames {
                start: 0,
                end: 44_144
            })
        );
    }

    #[test]
    fn rejects_bad_ranges() {
        assert!(trim_frames(5, 5, 48_000, 48_000).is_err());
        assert!(trim_frames(6, 5, 48_000, 48_000).is_err());
        assert!(trim_frames(0, 1001, 48_000, 48_000).is_err());
    }
}
