//! Effects applied to sections of the track, through the public API.
mod common;
use common::*;

use audio_core::{AudioError, EffectSection, HighPassSettings, NoiseGateSettings, limits};

const RATE: u32 = 48_000;

/// Frames per millisecond at [`RATE`].
const MS: usize = 48;

/// 3 s stereo 16-bit: 40 Hz + 1 kHz at amplitude 0.3 each.
fn mixture(dir: &tempfile::TempDir) -> (std::path::PathBuf, Vec<i16>) {
    let frames = 3 * RATE as usize;
    let lo = sine(40.0, 0.3, frames, 2, RATE);
    let hi = sine(1_000.0, 0.3, frames, 2, RATE);
    let input: Vec<i16> = lo
        .iter()
        .zip(&hi)
        .map(|(a, b)| ((a + b) * 32_767.0).round() as i16)
        .collect();
    let p = tmp_path(dir, "mix.wav");
    write_i16(&p, spec16(2, RATE), &input);
    (p, input)
}

fn high_pass(cutoff_hz: f32, start_ms: u64, end_ms: u64) -> EffectSection {
    EffectSection {
        start_ms,
        end_ms,
        high_pass: Some(HighPassSettings { cutoff_hz }),
        noise_gate: None,
    }
}

/// A gate at 0 dBFS closes on anything below full scale: a section that
/// is all but muted, the harshest possible edge.
fn mute(start_ms: u64, end_ms: u64) -> EffectSection {
    EffectSection {
        start_ms,
        end_ms,
        high_pass: None,
        noise_gate: Some(NoiseGateSettings { threshold_db: 0.0 }),
    }
}

/// Interleaved stereo frames `[from_ms, to_ms)`.
fn frames(s: &[i16], from_ms: usize, to_ms: usize) -> &[i16] {
    &s[2 * from_ms * MS..2 * to_ms * MS]
}

fn as_f32(s: &[i16]) -> Vec<f32> {
    s.iter().map(|&v| f32::from(v) / 32_768.0).collect()
}

/// Level of `freq` in `s` relative to amplitude 0.3, in dB.
fn level_db(s: &[i16], freq: f64) -> f64 {
    20.0 * (tone_magnitude(&as_f32(s), 2, 0, freq, f64::from(RATE)) / 0.3).log10()
}

/// Largest change between consecutive left-channel samples.
fn max_step(s: &[i16]) -> i32 {
    s.iter()
        .step_by(2)
        .collect::<Vec<_>>()
        .windows(2)
        .map(|w| (i32::from(*w[1]) - i32::from(*w[0])).abs())
        .max()
        .unwrap()
}

#[test]
fn effect_applies_only_inside_its_section() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    track
        .set_effect_sections(vec![high_pass(200.0, 1_000, 2_000)])
        .unwrap();
    let (_, _, out) = render_i16(&track, &tmp_path(&dir, "o.wav"));

    assert_eq!(frames(&out, 0, 1_000), frames(&input, 0, 1_000), "before");
    assert_eq!(
        frames(&out, 2_000, 3_000),
        frames(&input, 2_000, 3_000),
        "after"
    );
    // Inside, past the crossfade: the rumble is gone and the tone kept.
    let inside = frames(&out, 1_050, 1_950);
    assert!(level_db(inside, 40.0) < -25.0, "{}", level_db(inside, 40.0));
    assert!(level_db(inside, 1_000.0).abs() < 0.3);
}

#[test]
fn sections_keep_their_own_settings() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    // Given out of order: sections are sorted by Rust.
    track
        .set_effect_sections(vec![high_pass(200.0, 2_000, 3_000), mute(0, 1_000)])
        .unwrap();
    let (_, _, out) = render_i16(&track, &tmp_path(&dir, "o.wav"));

    let muted = frames(&out, 50, 950);
    // At the gate's -60 dB floor: 0.6 × 0.001 ≈ 20 LSB.
    let worst = muted.iter().map(|s| s.abs()).max().unwrap();
    assert!(worst <= 21, "first section not gated: {worst}");
    assert_eq!(frames(&out, 1_000, 2_000), frames(&input, 1_000, 2_000));
    let filtered = frames(&out, 2_050, 3_000);
    assert!(level_db(filtered, 40.0) < -25.0);
    assert!(level_db(filtered, 1_000.0).abs() < 0.3);
}

#[test]
fn section_edges_crossfade_without_clicks() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    track
        .set_effect_sections(vec![mute(1_000, 2_000), high_pass(2_000.0, 2_000, 2_500)])
        .unwrap();
    let (_, _, out) = render_i16(&track, &tmp_path(&dir, "o.wav"));

    // Switching to near-silence (or to a different filter) in one sample
    // would jump by up to the signal's amplitude (~20 000). A 5 ms ramp
    // spreads it over 240 samples: at most ~19 700 / 240 ≈ 82 per sample on
    // top of the signal's own steps.
    let dry_step = max_step(&input);
    for edge in [1_000, 2_000, 2_500] {
        let around = frames(&out, edge - 10, edge + 10);
        let step = max_step(around);
        assert!(
            step < dry_step + 100,
            "edge {edge} ms: {step} vs {dry_step}"
        );
    }
    // The ramps sit inside the sections: the frame before a section and the
    // frame after one are still dry.
    assert_eq!(
        &out[2 * (1_000 * MS - 1)..2 * 1_000 * MS],
        &input[2 * (1_000 * MS - 1)..2 * 1_000 * MS]
    );
    assert_eq!(
        &out[2 * 2_500 * MS..2 * 2_500 * MS + 2],
        &input[2 * 2_500 * MS..2 * 2_500 * MS + 2]
    );
}

#[test]
fn sections_partly_outside_the_trim_are_clipped_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    track.set_trim(500, 2_500).unwrap();
    track
        .set_effect_sections(vec![
            high_pass(200.0, 0, 1_000),
            high_pass(200.0, 2_000, 2_800),
            mute(2_800, 3_000), // entirely outside: no effect at all
        ])
        .unwrap();
    let (info, _, out) = render_i16(&track, &tmp_path(&dir, "o.wav"));
    assert_eq!(info.frame_count, 2_000 * MS as u64);

    // Output ms 0–500 = source 500–1000 (filtered), 500–1500 untouched,
    // 1500–2000 = source 2000–2500 (filtered).
    assert!(level_db(frames(&out, 100, 500), 40.0) < -20.0);
    assert_eq!(frames(&out, 500, 1_500), frames(&input, 1_000, 2_000));
    assert!(level_db(frames(&out, 1_550, 2_000), 40.0) < -20.0);
}

#[test]
fn a_section_covering_the_render_equals_whole_track_effects() {
    // No fades at the render's own edges: a section that spans the whole
    // trim is exactly the plain filter chain from the trim start.
    let dir = tempfile::tempdir().unwrap();
    let (src, _) = mixture(&dir);
    let a = load(&src).unwrap();
    a.set_trim(500, 2_500).unwrap();
    a.set_effect_sections(vec![high_pass(150.0, 0, 3_000)])
        .unwrap();
    let b = load(&src).unwrap();
    b.set_trim(500, 2_500).unwrap();
    b.set_effect_sections(vec![high_pass(150.0, 500, 2_500)])
        .unwrap();
    assert_eq!(
        render_i16(&a, &tmp_path(&dir, "a.wav")).2,
        render_i16(&b, &tmp_path(&dir, "b.wav")).2
    );
}

#[test]
fn invalid_sections_are_rejected_and_previous_kept() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    track.set_effect_sections(vec![mute(0, 1_000)]).unwrap();
    let before = render_i16(&track, &tmp_path(&dir, "before.wav")).2;
    assert_ne!(before, input);

    let rejected = |sections: Vec<EffectSection>| match track.set_effect_sections(sections) {
        Err(AudioError::InvalidFilterSettings { detail }) => detail,
        other => panic!("expected InvalidFilterSettings, got {other:?}"),
    };
    let overlap = rejected(vec![mute(0, 1_000), high_pass(100.0, 999, 2_000)]);
    assert!(overlap.contains("overlap"), "{overlap}");
    let past_end = rejected(vec![mute(0, 1_000), mute(2_000, 3_001)]);
    assert!(past_end.starts_with("section 1:"), "{past_end}");
    rejected(vec![mute(500, 500)]);
    rejected(vec![high_pass(10.0, 0, 1_000)]);
    rejected(vec![EffectSection {
        noise_gate: Some(NoiseGateSettings { threshold_db: 6.0 }),
        ..mute(0, 1_000)
    }]);
    let too_many = (0..=limits::MAX_EFFECT_SECTIONS as u64)
        .map(|i| mute(i * 10, i * 10 + 10))
        .collect();
    rejected(too_many);

    assert_eq!(render_i16(&track, &tmp_path(&dir, "after.wav")).2, before);

    // Touching sections are fine, and an empty list removes every effect.
    track
        .set_effect_sections(vec![mute(0, 1_000), mute(1_000, 2_000)])
        .unwrap();
    track.set_effect_sections(vec![]).unwrap();
    assert_eq!(render_i16(&track, &tmp_path(&dir, "none.wav")).2, input);
}

#[test]
fn a_section_without_effects_changes_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let (src, input) = mixture(&dir);
    let track = load(&src).unwrap();
    track
        .set_effect_sections(vec![EffectSection {
            start_ms: 500,
            end_ms: 1_500,
            high_pass: None,
            noise_gate: None,
        }])
        .unwrap();
    assert_eq!(render_i16(&track, &tmp_path(&dir, "o.wav")).2, input);
}
