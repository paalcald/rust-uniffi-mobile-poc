mod common;
use common::*;

use audio_core::AudioError;

/// Loads a ramp, applies the trim and returns the exported samples.
fn trimmed(
    rate: u32,
    channels: u16,
    frames: usize,
    start_ms: u64,
    end_ms: u64,
) -> (Vec<i16>, Vec<i16>) {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    let input = ramp(frames, channels);
    write_i16(&src, spec16(channels, rate), &input);
    let track = load(&src).unwrap();
    track.set_trim(start_ms, end_ms).unwrap();
    let (_, spec, out) = render_i16(&track, &tmp_path(&dir, "out.wav"));
    assert_eq!(spec, spec16(channels, rate));
    (input, out)
}

fn expect_frames(input: &[i16], channels: u16, start: usize, end: usize) -> &[i16] {
    &input[start * channels as usize..end * channels as usize]
}

#[test]
fn trim_from_start_is_bit_exact() {
    let (input, out) = trimmed(48_000, 1, 48_000, 0, 250);
    assert_eq!(out, expect_frames(&input, 1, 0, 12_000));
}

#[test]
fn trim_middle_stereo_keeps_channel_alignment() {
    let (input, out) = trimmed(48_000, 2, 48_000, 100, 300);
    assert_eq!(out, expect_frames(&input, 2, 4_800, 14_400));
}

#[test]
fn trim_to_end_includes_sub_millisecond_tail() {
    // 44_144 frames = 1000.997 ms, so duration_ms = 1000.
    let (input, out) = trimmed(44_100, 2, 44_144, 500, 1000);
    assert_eq!(out, expect_frames(&input, 2, 22_050, 44_144));
}

#[test]
fn frame_counts_at_several_rates() {
    for (rate, start_ms, end_ms, frames) in [
        (8_000u32, 10u64, 20u64, 80usize),
        (22_050, 1, 2, 22), // floor(22.05)=22 → floor(44.1)=44
        (44_100, 1, 2, 44), // 44 → 88
        (48_000, 333, 667, 16_032),
        (96_000, 0, 1, 96),
    ] {
        let (_, out) = trimmed(rate, 1, rate as usize, start_ms, end_ms);
        assert_eq!(out.len(), frames, "{rate} Hz {start_ms}-{end_ms} ms");
    }
}

#[test]
fn rejects_invalid_ranges_and_keeps_previous_trim() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(8_000, 1));
    let track = load(&src).unwrap();
    track.set_trim(100, 200).unwrap();

    for (s, e) in [(300, 300), (400, 300), (0, 1001), (u64::MAX - 1, u64::MAX)] {
        assert!(
            matches!(
                track.set_trim(s, e),
                Err(AudioError::InvalidTrimRange { .. })
            ),
            "{s}-{e} accepted"
        );
    }
    let (info, _, _) = render_i16(&track, &tmp_path(&dir, "o.wav"));
    assert_eq!(info.frame_count, 800);
}

#[test]
fn clear_trim_restores_full_length() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(8_000, 1));
    let track = load(&src).unwrap();
    track.set_trim(0, 10).unwrap();
    track.clear_trim();
    let (info, _, _) = render_i16(&track, &tmp_path(&dir, "o.wav"));
    assert_eq!(info.frame_count, 8_000);
}
