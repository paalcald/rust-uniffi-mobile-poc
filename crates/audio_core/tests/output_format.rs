//! 16/24-bit output selection through the public API.
mod common;
use common::*;

use audio_core::{HighPassSettings, OutputFormat};

fn render(
    track: &audio_core::AudioTrack,
    out: &std::path::Path,
    f: OutputFormat,
) -> (audio_core::RenderInfo, hound::WavSpec, Vec<i32>) {
    let info = track
        .render_to_file(out.to_str().unwrap().into(), f)
        .unwrap();
    let (spec, s) = read_int(out);
    (info, spec, s)
}

#[test]
fn track_info_reports_source_encoding() {
    let dir = tempfile::tempdir().unwrap();
    for (bits, float) in [
        (8u16, false),
        (16, false),
        (24, false),
        (32, false),
        (32, true),
    ] {
        let p = tmp_path(&dir, &format!("{bits}{float}.wav"));
        if float {
            write_f32(&p, 1, 8_000, &[0.0; 80]);
        } else {
            write_int(&p, 1, 8_000, bits, &[0; 80]);
        }
        let info = load(&p).unwrap().info();
        assert_eq!((info.bits_per_sample, info.is_float), (bits as u8, float));
    }
}

#[test]
fn twenty_four_bit_source_round_trips_bit_exactly() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s24.wav");
    let input = ramp24(4_800, 2);
    write_int(&src, 2, 48_000, 24, &input);
    let track = load(&src).unwrap();

    for f in [OutputFormat::MatchSource, OutputFormat::Pcm24] {
        let (info, spec, out) = render(&track, &tmp_path(&dir, "o.wav"), f);
        assert_eq!(
            (info.bits_per_sample, spec.bits_per_sample),
            (24, 24),
            "{f:?}"
        );
        assert_eq!(out, input, "{f:?}");
    }
}

#[test]
fn twenty_four_bit_trim_is_bit_exact() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s24.wav");
    let input = ramp24(48_000, 2);
    write_int(&src, 2, 48_000, 24, &input);
    let track = load(&src).unwrap();
    track.set_trim(250, 500).unwrap();
    let (_, _, out) = render(&track, &tmp_path(&dir, "o.wav"), OutputFormat::MatchSource);
    assert_eq!(out, &input[2 * 12_000..2 * 24_000]);
}

#[test]
fn twenty_four_bit_to_16_bit_rounds_to_nearest() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s24.wav");
    // 24-bit values whose low byte decides the rounding.
    let input = [
        0x12_3480, 0x12_347F, -0x12_3480, -0x12_3481, 8_388_607, -8_388_608,
    ];
    write_int(&src, 1, 8_000, 24, &pad(&input, 8));
    let (info, spec, out) = render(
        &load(&src).unwrap(),
        &tmp_path(&dir, "o.wav"),
        OutputFormat::Pcm16,
    );
    assert_eq!((info.bits_per_sample, spec.bits_per_sample), (16, 16));
    // round(x / 256), ties away from zero, saturated.
    assert_eq!(
        out[..6],
        [0x1235, 0x1234, -0x1235, -0x1235, 32_767, -32_768]
    );
}

#[test]
fn sixteen_bit_source_matches_to_16_and_widens_exactly_to_24() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "s16.wav");
    let input = ramp(800, 2);
    write_i16(&src, spec16(2, 8_000), &input);
    let track = load(&src).unwrap();

    let (info, _, out) = render(&track, &tmp_path(&dir, "m.wav"), OutputFormat::MatchSource);
    assert_eq!(info.bits_per_sample, 16);
    assert_eq!(out, input.iter().map(|&s| i32::from(s)).collect::<Vec<_>>());

    let (info, _, out) = render(&track, &tmp_path(&dir, "w.wav"), OutputFormat::Pcm24);
    assert_eq!(info.bits_per_sample, 24);
    assert_eq!(
        out,
        input.iter().map(|&s| i32::from(s) << 8).collect::<Vec<_>>()
    );
}

#[test]
fn eight_bit_and_float_sources_resolve_match_source() {
    let dir = tempfile::tempdir().unwrap();
    let p8 = tmp_path(&dir, "s8.wav");
    write_int(&p8, 1, 8_000, 8, &pad(&[-128, 0, 127], 8));
    let (info, _, _) = render(
        &load(&p8).unwrap(),
        &tmp_path(&dir, "o8.wav"),
        OutputFormat::MatchSource,
    );
    assert_eq!(info.bits_per_sample, 16);

    let pf = tmp_path(&dir, "sf.wav");
    write_f32(&pf, 1, 8_000, &pad(&[0.5, -0.25, 1.5], 8));
    let (info, _, out) = render(
        &load(&pf).unwrap(),
        &tmp_path(&dir, "of.wav"),
        OutputFormat::MatchSource,
    );
    assert_eq!(info.bits_per_sample, 24);
    assert_eq!(info.clipped_samples, 1);
    assert_eq!(out[..3], [4_194_304, -2_097_152, 8_388_607]);
}

#[test]
fn filtered_24_bit_output_keeps_low_level_detail() {
    // A -110 dBFS tone is below 16-bit resolution but representable in 24-bit.
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "quiet.wav");
    let tone: Vec<i32> = sine(1_000.0, 3.2e-6 * 8_388_608.0, 48_000, 1, 48_000)
        .iter()
        .map(|v| v.round() as i32)
        .collect();
    write_int(&src, 1, 48_000, 24, &tone);
    let track = load(&src).unwrap();
    track
        .set_high_pass(Some(HighPassSettings { cutoff_hz: 100.0 }))
        .unwrap();

    let (_, _, out16) = render(&track, &tmp_path(&dir, "o16.wav"), OutputFormat::Pcm16);
    let (_, _, out24) = render(&track, &tmp_path(&dir, "o24.wav"), OutputFormat::Pcm24);
    assert!(
        out16.iter().all(|&s| s == 0),
        "16-bit should quantize the tone away"
    );
    assert!(
        out24.iter().filter(|&&s| s != 0).count() > 40_000,
        "24-bit lost the tone"
    );
}
