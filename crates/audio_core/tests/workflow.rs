//! The complete demo workflow, as the apps drive it, through the public API:
//! load → inspect → edit → preview → re-edit → preview → export → verify.
mod common;
use common::*;

use audio_core::{AudioError, HighPassSettings, NoiseGateSettings, OutputFormat};

#[test]
fn complete_edit_preview_export_workflow() {
    let dir = tempfile::tempdir().unwrap();
    let rate = 48_000;

    // A 24-bit stereo "recording": 1 s hiss, 2 s tone + rumble, 1 s hiss.
    let hiss = |n: usize| -> Vec<f32> {
        (0..n)
            .map(|i| 0.003 * ((i * 7_919 % 1_000) as f32 / 500.0 - 1.0))
            .collect()
    };
    let mut mono = hiss(rate);
    let tone = sine(1_000.0, 0.25, 2 * rate, 1, rate as u32);
    let rumble = sine(40.0, 0.25, 2 * rate, 1, rate as u32);
    mono.extend(
        tone.iter()
            .zip(&rumble)
            .zip(hiss(2 * rate))
            .map(|((t, r), h)| t + r + h),
    );
    mono.extend(hiss(rate));
    let stereo: Vec<i32> = mono
        .iter()
        .flat_map(|&v| [(v * 8_388_608.0) as i32; 2])
        .collect();
    let src = tmp_path(&dir, "recording.wav");
    write_int(&src, 2, rate as u32, 24, &stereo);
    let src_bytes = std::fs::read(&src).unwrap();

    // 1. Load and inspect.
    let track = load(&src).unwrap();
    let info = track.info();
    assert_eq!(
        (info.duration_ms, info.channels, info.sample_rate_hz),
        (4_000, 2, 48_000)
    );
    assert_eq!((info.bits_per_sample, info.is_float), (24, false));

    // 2. A mistaken edit is rejected and changes nothing.
    assert!(matches!(
        track.set_trim(500, 9_000),
        Err(AudioError::InvalidTrimRange { .. })
    ));

    // 3. Edit and render a preview (same call the apps make).
    track.set_trim(500, 3_500).unwrap();
    let high_pass = Some(HighPassSettings { cutoff_hz: 100.0 });
    set_effects(&track, high_pass, None).unwrap();
    let preview = tmp_path(&dir, "preview.wav");
    let p1 = track
        .render_to_file(preview.to_str().unwrap().into(), OutputFormat::MatchSource)
        .unwrap();
    assert_eq!(
        (p1.duration_ms, p1.frame_count, p1.bits_per_sample),
        (3_000, 144_000, 24)
    );

    // 4. Re-edit (enable the gate) and preview again, overwriting the old preview.
    let gate = Some(NoiseGateSettings {
        threshold_db: -45.0,
    });
    set_effects(&track, high_pass, gate).unwrap();
    let p2 = track
        .render_to_file(preview.to_str().unwrap().into(), OutputFormat::MatchSource)
        .unwrap();
    assert_eq!(p2.frame_count, 144_000);

    // 5. Export with the same settings: identical to the latest preview.
    let export = tmp_path(&dir, "final.wav");
    track
        .render_to_file(export.to_str().unwrap().into(), OutputFormat::MatchSource)
        .unwrap();
    assert_eq!(
        std::fs::read(&export).unwrap(),
        std::fs::read(&preview).unwrap()
    );

    // 6. The export is a valid WAV that loads again with the expected metadata.
    let reloaded = load(&export).unwrap().info();
    assert_eq!(
        (
            reloaded.duration_ms,
            reloaded.channels,
            reloaded.bits_per_sample
        ),
        (3_000, 2, 24)
    );

    // 7. The processing is audible in the numbers.
    let (_, ints) = read_int(&export);
    let out: Vec<f32> = ints.iter().map(|&s| s as f32 / 8_388_608.0).collect();
    let r = rate as f64;
    let mid = &out[2 * rate..2 * 2 * rate]; // export 1.0–2.0 s = tone + rumble
    let db = |m: f64| 20.0 * (m / 0.25).log10();
    assert!(
        db(tone_magnitude(mid, 2, 0, 40.0, r)) < -14.0,
        "rumble not reduced"
    );
    assert!(
        db(tone_magnitude(mid, 2, 0, 1_000.0, r)).abs() < 0.1,
        "tone changed"
    );
    let lead_in = &out[..2 * rate / 2]; // export 0.0–0.5 s = hiss only
    // The gate attenuates to its -60 dB floor (not to silence); 24-bit output
    // keeps that residue, so check the attenuation, not for zeros.
    let src_hiss = rms(&mono[rate / 2..rate], 1, 0, 0);
    let gated_db = 20.0 * (rms(lead_in, 2, 0, 0) / src_hiss).log10();
    assert!(gated_db < -55.0, "hiss only {gated_db:.1} dB down");
    assert_eq!(
        out.iter().step_by(2).collect::<Vec<_>>(),
        out.iter().skip(1).step_by(2).collect::<Vec<_>>(),
        "stereo channels diverged"
    );

    // 8. The source is untouched, and preview and export were separate files.
    assert_eq!(std::fs::read(&src).unwrap(), src_bytes);
    assert_eq!(
        std::fs::read_dir(dir.path()).unwrap().count(),
        3,
        "stray temp files"
    );
}
