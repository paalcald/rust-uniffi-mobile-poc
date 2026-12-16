//! The waveform summary through the public API.
mod common;
use common::*;

#[test]
fn peaks_follow_a_known_signal() {
    // 1 s mono at 8 kHz: silence, then a 0.5 square wave, then -0.25 DC.
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s.wav");
    let mut samples = vec![0i16; 4_000];
    samples.extend((0..2_000).map(|i| if i % 2 == 0 { 16_384 } else { -16_384 }));
    samples.extend(vec![-8_192i16; 2_000]);
    write_i16(&src, spec16(1, 8_000), &samples);

    let w = load(&src).unwrap().waveform(4);
    assert_eq!(w.mins, vec![0.0, 0.0, -0.5, -0.25]);
    assert_eq!(w.maxs, vec![0.0, 0.0, 0.5, -0.25]);
}

#[test]
fn stereo_peaks_combine_both_channels() {
    // Left always positive, right always negative.
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s.wav");
    let samples: Vec<i16> = (0..8_000).flat_map(|_| [16_384, -8_192]).collect();
    write_i16(&src, spec16(2, 8_000), &samples);

    let w = load(&src).unwrap().waveform(10);
    assert!(w.maxs.iter().all(|&v| v == 0.5));
    assert!(w.mins.iter().all(|&v| v == -0.25));
}

#[test]
fn bucket_count_is_clamped() {
    let dir = tempfile::tempdir().unwrap();
    let long = tmp_path(&dir, "long.wav");
    write_i16(&long, spec16(1, 48_000), &vec![0; 48_000]);
    let track = load(&long).unwrap();
    assert_eq!(track.waveform(0).mins.len(), 1);
    assert_eq!(track.waveform(1_000).maxs.len(), 1_000);
    assert_eq!(
        track.waveform(u32::MAX).maxs.len(),
        audio_core::limits::MAX_WAVEFORM_BUCKETS as usize
    );

    // A 1 ms file has 8 frames at 8 kHz: never more buckets than frames.
    let short = tmp_path(&dir, "short.wav");
    write_i16(&short, spec16(1, 8_000), &[100; 8]);
    let w = load(&short).unwrap().waveform(500);
    assert_eq!(w.mins.len(), 8);
    assert_eq!(w.mins.len(), w.maxs.len());
}
