//! Load/metadata contract. Every input is generated, so there are no external fixtures.

use std::path::{Path, PathBuf};

use audio_core::{AudioError, AudioTrack, limits};
use hound::{SampleFormat, WavSpec, WavWriter};

fn write_wav(dir: &Path, name: &str, spec: WavSpec, frames: u32) -> PathBuf {
    let path = dir.join(name);
    let mut w = WavWriter::create(&path, spec).unwrap();
    for i in 0..frames * u32::from(spec.channels) {
        match (spec.sample_format, spec.bits_per_sample) {
            (SampleFormat::Float, _) => w.write_sample((i as f32 * 0.01).sin() * 0.5).unwrap(),
            (_, 8) => w.write_sample((i % 100) as i8).unwrap(),
            (_, 16) => w.write_sample((i % 1000) as i16).unwrap(),
            _ => w.write_sample((i % 1000) as i32).unwrap(),
        }
    }
    w.finalize().unwrap();
    path
}

fn spec(channels: u16, sample_rate: u32, bits: u16, fmt: SampleFormat) -> WavSpec {
    WavSpec {
        channels,
        sample_rate,
        bits_per_sample: bits,
        sample_format: fmt,
    }
}

fn load(p: &Path) -> Result<std::sync::Arc<AudioTrack>, AudioError> {
    AudioTrack::load(p.to_str().unwrap().to_owned())
}

#[test]
fn loads_mono_16bit_metadata() {
    let dir = tempfile::tempdir().unwrap();
    let p = write_wav(
        dir.path(),
        "m.wav",
        spec(1, 48_000, 16, SampleFormat::Int),
        48_000,
    );
    let info = load(&p).unwrap().info();
    assert_eq!(info.duration_ms, 1000);
    assert_eq!(info.sample_rate_hz, 48_000);
    assert_eq!(info.channels, 1);
    assert_eq!(info.frame_count, 48_000);
}

#[test]
fn stereo_frame_count_is_not_sample_count() {
    let dir = tempfile::tempdir().unwrap();
    let p = write_wav(
        dir.path(),
        "s.wav",
        spec(2, 44_100, 16, SampleFormat::Int),
        22_050,
    );
    let info = load(&p).unwrap().info();
    assert_eq!(info.channels, 2);
    assert_eq!(info.frame_count, 22_050);
    assert_eq!(info.duration_ms, 500);
}

#[test]
fn accepts_all_supported_encodings() {
    let dir = tempfile::tempdir().unwrap();
    for (bits, fmt) in [
        (8, SampleFormat::Int),
        (16, SampleFormat::Int),
        (24, SampleFormat::Int),
        (32, SampleFormat::Int),
        (32, SampleFormat::Float),
    ] {
        let p = write_wav(
            dir.path(),
            &format!("{bits}{fmt:?}.wav"),
            spec(1, 8_000, bits, fmt),
            800,
        );
        assert_eq!(
            load(&p).unwrap().info().duration_ms,
            100,
            "{bits}-bit {fmt:?}"
        );
    }
}

#[test]
fn duration_rounds_down_and_sub_millisecond_files_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let s = spec(1, 44_100, 16, SampleFormat::Int);
    // 44_144 frames = 1000.997 ms, which rounds down to 1000.
    let p = write_wav(dir.path(), "r.wav", s, 44_144);
    assert_eq!(load(&p).unwrap().info().duration_ms, 1000);
    // 44 frames = 0.998 ms: no whole millisecond, so the ms API couldn't address it.
    let p = write_wav(dir.path(), "short.wav", s, 44);
    assert!(matches!(load(&p), Err(AudioError::InvalidAudioData { .. })));
    // 45 frames = 1.02 ms: accepted.
    let p = write_wav(dir.path(), "ok.wav", s, 45);
    assert_eq!(load(&p).unwrap().info().duration_ms, 1);
}

#[test]
fn accepts_exactly_the_duration_limit_and_rejects_one_frame_more() {
    let dir = tempfile::tempdir().unwrap();
    let sr = 8_000;
    let max = (limits::MAX_DURATION_SECONDS * u64::from(sr)) as u32;
    let ok = write_wav(
        dir.path(),
        "ok.wav",
        spec(1, sr, 16, SampleFormat::Int),
        max,
    );
    assert!(load(&ok).is_ok());
    let over = write_wav(
        dir.path(),
        "over.wav",
        spec(1, sr, 16, SampleFormat::Int),
        max + 1,
    );
    assert!(matches!(
        load(&over),
        Err(AudioError::DurationLimitExceeded { .. })
    ));
}

#[test]
fn rejects_more_than_two_channels() {
    let dir = tempfile::tempdir().unwrap();
    let p = write_wav(
        dir.path(),
        "c3.wav",
        spec(3, 48_000, 16, SampleFormat::Int),
        10,
    );
    assert!(matches!(
        load(&p),
        Err(AudioError::UnsupportedChannelCount { .. })
    ));
}

#[test]
fn rejects_out_of_range_sample_rate() {
    let dir = tempfile::tempdir().unwrap();
    let p = write_wav(
        dir.path(),
        "lo.wav",
        spec(1, 4_000, 16, SampleFormat::Int),
        10,
    );
    assert!(matches!(
        load(&p),
        Err(AudioError::UnsupportedFormat { .. })
    ));
}

#[test]
fn rejects_empty_data_chunk() {
    let dir = tempfile::tempdir().unwrap();
    let p = write_wav(
        dir.path(),
        "empty.wav",
        spec(1, 48_000, 16, SampleFormat::Int),
        0,
    );
    assert!(matches!(load(&p), Err(AudioError::InvalidAudioData { .. })));
}

#[test]
fn missing_file_is_file_not_found() {
    let err = AudioTrack::load("/definitely/not/here.wav".into()).unwrap_err();
    assert!(matches!(err, AudioError::FileNotFound { .. }));
}

#[test]
fn garbage_is_invalid_audio_data() {
    let dir = tempfile::tempdir().unwrap();
    let p = dir.path().join("junk.wav");
    std::fs::write(&p, b"definitely not a RIFF file, just some text").unwrap();
    assert!(matches!(load(&p), Err(AudioError::InvalidAudioData { .. })));
}

#[test]
fn truncated_header_is_invalid_audio_data() {
    let dir = tempfile::tempdir().unwrap();
    let good = write_wav(
        dir.path(),
        "g.wav",
        spec(1, 48_000, 16, SampleFormat::Int),
        100,
    );
    let bytes = std::fs::read(&good).unwrap();
    let p = dir.path().join("trunc.wav");
    std::fs::write(&p, &bytes[..20]).unwrap();
    assert!(matches!(load(&p), Err(AudioError::InvalidAudioData { .. })));
}

#[test]
fn truncated_data_chunk_is_invalid_audio_data() {
    // The header declares 1 s, but only about half of the data bytes exist.
    let dir = tempfile::tempdir().unwrap();
    for (bits, fmt) in [
        (8, SampleFormat::Int),
        (16, SampleFormat::Int),
        (24, SampleFormat::Int),
        (32, SampleFormat::Float),
    ] {
        let good = write_wav(dir.path(), "full.wav", spec(2, 8_000, bits, fmt), 8_000);
        let bytes = std::fs::read(&good).unwrap();
        let p = dir.path().join(format!("cut{bits}{fmt:?}.wav"));
        std::fs::write(&p, &bytes[..bytes.len() / 2]).unwrap();
        assert!(
            matches!(load(&p), Err(AudioError::InvalidAudioData { .. })),
            "{bits}-bit {fmt:?} truncated file was accepted"
        );
    }
}

#[test]
fn missing_only_the_final_byte_is_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let good = write_wav(
        dir.path(),
        "full.wav",
        spec(1, 8_000, 16, SampleFormat::Int),
        800,
    );
    let bytes = std::fs::read(&good).unwrap();
    let p = dir.path().join("minus1.wav");
    std::fs::write(&p, &bytes[..bytes.len() - 1]).unwrap();
    assert!(matches!(load(&p), Err(AudioError::InvalidAudioData { .. })));
}

#[test]
fn version_is_exposed() {
    assert_eq!(audio_core::core_version(), env!("CARGO_PKG_VERSION"));
}
