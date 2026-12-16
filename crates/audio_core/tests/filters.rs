//! End-to-end filter behaviour through the public API (render → 16-bit WAV → reload).
mod common;
use common::*;

use audio_core::{AudioError, HighPassSettings, NoiseGateSettings, OutputFormat};

const RATE: u32 = 48_000;

/// Stereo mixture: 50 Hz + 1 kHz, each at amplitude 0.3.
fn mixture(dir: &tempfile::TempDir, secs: f32) -> std::path::PathBuf {
    let frames = (secs * RATE as f32) as usize;
    let lo = sine(50.0, 0.3, frames, 2, RATE);
    let hi = sine(1_000.0, 0.3, frames, 2, RATE);
    let mix: Vec<f32> = lo.iter().zip(&hi).map(|(a, b)| a + b).collect();
    let p = tmp_path(dir, "mix.wav");
    write_f32(&p, 2, RATE, &mix);
    p
}

#[test]
fn high_pass_attenuates_low_component_of_mixture_on_both_channels() {
    let dir = tempfile::tempdir().unwrap();
    let track = load(&mixture(&dir, 1.0)).unwrap();
    track
        .set_high_pass(Some(HighPassSettings { cutoff_hz: 200.0 }))
        .unwrap();
    let out = render_f32(&track, &tmp_path(&dir, "o.wav"));
    let settled = &out[2 * 9_600..]; // skip 0.2 s of settling
    for ch in 0..2 {
        let lo = tone_magnitude(settled, 2, ch, 50.0, RATE as f64);
        let hi = tone_magnitude(settled, 2, ch, 1_000.0, RATE as f64);
        assert!(20.0 * (lo / 0.3).log10() < -23.0, "ch{ch} 50 Hz: {lo}");
        assert!(
            (20.0 * (hi / 0.3).log10()).abs() < 0.2,
            "ch{ch} 1 kHz: {hi}"
        );
    }
}

#[test]
fn filter_state_starts_at_trim_start() {
    // Rendering a trimmed region must equal rendering a file that contains
    // only that region: earlier audio must not leak in through filter state.
    let dir = tempfile::tempdir().unwrap();
    let full = sine(50.0, 0.8, RATE as usize, 1, RATE);
    let src = tmp_path(&dir, "full.wav");
    write_f32(&src, 1, RATE, &full);
    let part = tmp_path(&dir, "part.wav");
    write_f32(&part, 1, RATE, &full[24_000..36_000]); // 500–750 ms

    let hp = Some(HighPassSettings { cutoff_hz: 100.0 });
    let gate = Some(NoiseGateSettings {
        threshold_db: -30.0,
    });

    let a = load(&src).unwrap();
    a.set_trim(500, 750).unwrap();
    a.set_high_pass(hp).unwrap();
    a.set_noise_gate(gate).unwrap();
    let b = load(&part).unwrap();
    b.set_high_pass(hp).unwrap();
    b.set_noise_gate(gate).unwrap();

    assert_eq!(
        render_i16(&a, &tmp_path(&dir, "a.wav")).2,
        render_i16(&b, &tmp_path(&dir, "b.wav")).2
    );
}

#[test]
fn gate_removes_quiet_section_and_keeps_loud_one() {
    let dir = tempfile::tempdir().unwrap();
    // 0.5 s at -12 dBFS, then 1 s of -50 dBFS "noise" tone.
    let mut x = sine(1_000.0, 0.25, RATE as usize / 2, 1, RATE);
    x.extend(sine(1_000.0, 0.00316, RATE as usize, 1, RATE));
    let src = tmp_path(&dir, "g.wav");
    write_f32(&src, 1, RATE, &x);

    let track = load(&src).unwrap();
    track
        .set_noise_gate(Some(NoiseGateSettings {
            threshold_db: -40.0,
        }))
        .unwrap();
    let out = render_f32(&track, &tmp_path(&dir, "o.wav"));

    let loud = rms(&out[480..24_000], 1, 0, 0);
    assert!(
        (20.0 * (loud / 0.25 * 2f32.sqrt()).log10()).abs() < 0.1,
        "loud part changed: {loud}"
    );
    // From 600 ms after the drop: at the -60 dB floor, which is below 16-bit resolution.
    let tail = rms(&out[24_000 + 28_800..], 1, 0, 0);
    assert!(tail < 1e-4, "quiet part not gated: {tail}");
}

#[test]
fn invalid_filter_settings_are_rejected_and_previous_kept() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(8_000, 1));
    let track = load(&src).unwrap();

    track
        .set_high_pass(Some(HighPassSettings { cutoff_hz: 1_000.0 }))
        .unwrap();
    for cutoff in [0.0, 19.0, 3_601.0, f32::NAN] {
        assert!(matches!(
            track.set_high_pass(Some(HighPassSettings { cutoff_hz: cutoff })),
            Err(AudioError::InvalidFilterSettings { .. })
        ));
    }
    for t in [-97.0, 1.0, f32::INFINITY] {
        assert!(matches!(
            track.set_noise_gate(Some(NoiseGateSettings { threshold_db: t })),
            Err(AudioError::InvalidFilterSettings { .. })
        ));
    }
    // The 1 kHz high-pass is still active: the ramp's huge low-frequency content changes.
    let filtered = render_i16(&track, &tmp_path(&dir, "f.wav")).2;
    assert_ne!(filtered, ramp(8_000, 1));
}

#[test]
fn disabling_filters_restores_bit_exact_output() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s.wav");
    let input = ramp(4_800, 2);
    write_i16(&src, spec16(2, RATE), &input);
    let track = load(&src).unwrap();
    track
        .set_high_pass(Some(HighPassSettings { cutoff_hz: 500.0 }))
        .unwrap();
    track
        .set_noise_gate(Some(NoiseGateSettings {
            threshold_db: -20.0,
        }))
        .unwrap();
    track.set_high_pass(None).unwrap();
    track.set_noise_gate(None).unwrap();
    assert_eq!(render_i16(&track, &tmp_path(&dir, "o.wav")).2, input);
}

#[test]
fn combined_chain_output_is_finite_and_full_length() {
    let dir = tempfile::tempdir().unwrap();
    let track = load(&mixture(&dir, 2.0)).unwrap();
    track.set_trim(250, 1_750).unwrap();
    track
        .set_high_pass(Some(HighPassSettings { cutoff_hz: 80.0 }))
        .unwrap();
    track
        .set_noise_gate(Some(NoiseGateSettings {
            threshold_db: -45.0,
        }))
        .unwrap();
    let out = tmp_path(&dir, "o.wav");
    let info = track
        .render_to_file(out.to_str().unwrap().into(), OutputFormat::Pcm16)
        .unwrap();
    assert_eq!(info.frame_count, 72_000);
    assert_eq!(info.duration_ms, 1_500);
    assert_eq!(info.channels, 2);
}
