mod common;
use common::*;

use audio_core::AudioError;
use audio_core::OutputFormat;

#[test]
fn untrimmed_render_round_trips_16bit_exactly_and_leaves_source_unchanged() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    let input = ramp(4_410, 2);
    write_i16(&src, spec16(2, 44_100), &input);
    let before = std::fs::read(&src).unwrap();

    let track = load(&src).unwrap();
    let out = tmp_path(&dir, "out.wav");
    let (info, spec, samples) = render_i16(&track, &out);

    assert_eq!(samples, input);
    assert_eq!(spec, spec16(2, 44_100));
    assert_eq!(info.frame_count, 4_410);
    assert_eq!(info.duration_ms, 100);
    assert_eq!(info.clipped_samples, 0);
    assert_eq!(info.output_path, out.to_str().unwrap());
    assert_eq!(std::fs::read(&src).unwrap(), before, "source modified");
}

#[test]
fn rendered_file_loads_again_with_same_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_f32(&src, 1, 48_000, &sine(440.0, 0.5, 24_000, 1, 48_000));
    let track = load(&src).unwrap();
    track.set_trim(100, 400).unwrap();
    let out = tmp_path(&dir, "out.wav");
    let info = track
        .render_to_file(out.to_str().unwrap().into(), OutputFormat::Pcm16)
        .unwrap();
    let reloaded = load(&out).unwrap().info();
    assert_eq!(reloaded.frame_count, info.frame_count);
    assert_eq!(reloaded.duration_ms, 300);
    assert_eq!(reloaded.sample_rate_hz, 48_000);
    assert_eq!(reloaded.channels, 1);
}

#[test]
fn float_input_over_full_scale_is_clamped_and_counted() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_f32(&src, 1, 8_000, &pad(&[0.5, 1.5, -3.0, 0.0], 8));
    let track = load(&src).unwrap();
    let (info, _, samples) = render_i16(&track, &tmp_path(&dir, "o.wav"));
    assert_eq!(info.clipped_samples, 2);
    assert_eq!(samples[..4], [16_384, i16::MAX, i16::MIN, 0]);
}

#[test]
fn refuses_to_overwrite_source_under_any_name() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("sub")).unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(800, 1));
    let before = std::fs::read(&src).unwrap();
    let track = load(&src).unwrap();

    let hard_link = dir.path().join("SRC.wav");
    std::fs::hard_link(&src, &hard_link).unwrap();
    #[cfg(unix)]
    let sym_link = {
        let l = dir.path().join("link.wav");
        std::os::unix::fs::symlink(&src, &l).unwrap();
        l
    };

    for p in [
        src.clone(),
        dir.path().join("sub/../src.wav"),
        // Same file under another name, like different case on a
        // case-insensitive filesystem.
        hard_link,
        #[cfg(unix)]
        sym_link,
    ] {
        let err = track
            .render_to_file(p.to_str().unwrap().into(), OutputFormat::Pcm16)
            .unwrap_err();
        assert!(matches!(err, AudioError::OutputWriteFailed { .. }), "{p:?}");
    }
    assert_eq!(std::fs::read(&src).unwrap(), before);
}

#[test]
fn overwrites_previous_render() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(8_000, 1));
    let track = load(&src).unwrap();
    let out = tmp_path(&dir, "preview.wav");
    render_i16(&track, &out);
    track.set_trim(0, 100).unwrap();
    let (_, _, samples) = render_i16(&track, &out);
    assert_eq!(samples.len(), 800);
}

#[test]
fn missing_output_directory_is_output_write_failed() {
    let dir = tempfile::tempdir().unwrap();
    let src = tmp_path(&dir, "src.wav");
    write_i16(&src, spec16(1, 8_000), &ramp(800, 1));
    let track = load(&src).unwrap();
    let out = dir.path().join("nope/out.wav");
    assert!(matches!(
        track.render_to_file(out.to_str().unwrap().into(), OutputFormat::Pcm16),
        Err(AudioError::OutputWriteFailed { .. })
    ));
}
