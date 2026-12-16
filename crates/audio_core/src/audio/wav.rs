//! WAV decoding.
//!
//! Supported input: PCM integer at 8, 16, 24 or 32 bits, or IEEE float at
//! 32 bits, mono or stereo, 8–192 kHz, at most
//! [`limits::MAX_DURATION_SECONDS`]. WAVE_FORMAT_EXTENSIBLE headers are
//! accepted. Everything is validated from the header **before** the sample
//! buffer is allocated.
//!
//! Integer samples are scaled by `1 / 2^(bits-1)`, so full-scale negative is
//! exactly -1.0 and full-scale positive is just under 1.0. Float samples are
//! taken as-is; out-of-range values are clamped on export, not on import.
//! Non-finite float samples (NaN, ±inf) make the file invalid.

use std::io::{Read, Seek};

use crate::audio::buffer::AudioBuffer;
use crate::error::AudioError;
use crate::limits;

/// Opens, validates and fully decodes a WAV file.
pub(crate) fn read(path: &str) -> Result<AudioBuffer, AudioError> {
    let reader = hound::WavReader::open(path).map_err(|e| AudioError::from_read(e, path))?;
    let frames = validate(&reader)?;
    decode(reader, frames)
}

/// Checks the header against the supported contract and limits. Returns the
/// declared frame count.
fn validate<R: Read>(reader: &hound::WavReader<R>) -> Result<usize, AudioError> {
    let spec = reader.spec();

    match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Int, 8 | 16 | 24 | 32) | (hound::SampleFormat::Float, 32) => {}
        (fmt, bits) => {
            return Err(AudioError::UnsupportedFormat {
                detail: format!("{fmt:?} {bits}-bit samples"),
            });
        }
    }

    if !(limits::MIN_CHANNELS..=limits::MAX_CHANNELS).contains(&spec.channels) {
        return Err(AudioError::UnsupportedChannelCount {
            detail: format!("{} channels (mono or stereo only)", spec.channels),
        });
    }

    if !(limits::MIN_SAMPLE_RATE_HZ..=limits::MAX_SAMPLE_RATE_HZ).contains(&spec.sample_rate) {
        return Err(AudioError::UnsupportedFormat {
            detail: format!("sample rate {} Hz", spec.sample_rate),
        });
    }

    // hound's `duration()` is the frame count declared by the data-chunk header.
    let frames = u64::from(reader.duration());
    if frames == 0 {
        return Err(AudioError::InvalidAudioData {
            detail: "file contains no audio frames".into(),
        });
    }

    let max_frames = limits::MAX_DURATION_SECONDS * u64::from(spec.sample_rate);
    if frames > max_frames {
        return Err(AudioError::DurationLimitExceeded {
            detail: format!(
                "{} ms exceeds the {} s limit",
                frames * 1000 / u64::from(spec.sample_rate),
                limits::MAX_DURATION_SECONDS
            ),
        });
    }

    let bytes = frames * u64::from(spec.channels) * size_of::<f32>() as u64;
    if bytes > limits::MAX_DECODED_BYTES {
        return Err(AudioError::DurationLimitExceeded {
            detail: format!(
                "{bytes} bytes of decoded audio exceeds the {} byte memory budget",
                limits::MAX_DECODED_BYTES
            ),
        });
    }

    // Bounded by the checks above, so this always fits.
    Ok(usize::try_from(frames).expect("frame count bounded by limits"))
}

fn decode<R: Read + Seek>(
    mut reader: hound::WavReader<R>,
    frames: usize,
) -> Result<AudioBuffer, AudioError> {
    let spec = reader.spec();
    let len = frames * usize::from(spec.channels);
    // Fallible: on a memory-starved device, report an error instead of
    // aborting the process.
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(len)
        .map_err(|_| AudioError::DurationLimitExceeded {
            detail: format!("not enough memory to decode {len} samples"),
        })?;

    // A data chunk shorter than its header declares (for example an
    // interrupted download) makes the iterator return an error before `len`
    // samples are read.
    let truncated = |e: hound::Error| AudioError::InvalidAudioData {
        detail: format!("data chunk shorter than the {frames} frames its header declares: {e}"),
    };

    match spec.sample_format {
        hound::SampleFormat::Float => {
            for (i, s) in reader.samples::<f32>().enumerate() {
                let s = s.map_err(truncated)?;
                // NaN/inf would permanently poison filter state downstream.
                if !s.is_finite() {
                    return Err(AudioError::InvalidAudioData {
                        detail: format!("non-finite float sample ({s}) at index {i}"),
                    });
                }
                samples.push(s);
            }
        }
        hound::SampleFormat::Int => {
            let scale = 1.0 / (1u64 << (spec.bits_per_sample - 1)) as f32;
            for s in reader.samples::<i32>() {
                samples.push(s.map_err(truncated)? as f32 * scale);
            }
        }
    }

    if samples.len() != len {
        return Err(AudioError::InvalidAudioData {
            detail: format!("decoded {} samples, header declares {len}", samples.len()),
        });
    }

    Ok(AudioBuffer::new(samples, spec.channels, spec.sample_rate))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{SampleFormat, WavSpec, WavWriter};

    fn spec(channels: u16, bits: u16, fmt: SampleFormat) -> WavSpec {
        WavSpec {
            channels,
            sample_rate: 8_000,
            bits_per_sample: bits,
            sample_format: fmt,
        }
    }

    fn path(dir: &tempfile::TempDir, name: &str) -> String {
        dir.path().join(name).to_str().unwrap().to_owned()
    }

    #[test]
    fn int16_scaling_and_interleaving() {
        let dir = tempfile::tempdir().unwrap();
        let p = path(&dir, "a.wav");
        let mut w = WavWriter::create(&p, spec(2, 16, SampleFormat::Int)).unwrap();
        // frame 0: L=-32768 R=16384, frame 1: L=0 R=32767
        for s in [i16::MIN, 16_384, 0, i16::MAX] {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();

        let b = read(&p).unwrap();
        assert_eq!(b.channels(), 2);
        assert_eq!(b.frames(), 2);
        assert_eq!(b.samples()[0], -1.0);
        assert_eq!(b.samples()[1], 0.5);
        assert_eq!(b.samples()[2], 0.0);
        assert!((b.samples()[3] - 32_767.0 / 32_768.0).abs() < 1e-7);
    }

    #[test]
    fn int8_and_int24_full_scale() {
        let dir = tempfile::tempdir().unwrap();
        for (bits, min, max) in [(8u16, -128i32, 127i32), (24, -(1 << 23), (1 << 23) - 1)] {
            let p = path(&dir, &format!("{bits}.wav"));
            let mut w = WavWriter::create(&p, spec(1, bits, SampleFormat::Int)).unwrap();
            w.write_sample(min).unwrap();
            w.write_sample(max).unwrap();
            w.finalize().unwrap();
            let b = read(&p).unwrap();
            assert_eq!(b.samples()[0], -1.0, "{bits}-bit min");
            assert!(
                b.samples()[1] > 0.99 && b.samples()[1] < 1.0,
                "{bits}-bit max"
            );
        }
    }

    #[test]
    fn non_finite_float_samples_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        for bad in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            let p = path(&dir, "bad.wav");
            let mut w = WavWriter::create(&p, spec(1, 32, SampleFormat::Float)).unwrap();
            for s in [0.1, bad, 0.2] {
                w.write_sample(s).unwrap();
            }
            w.finalize().unwrap();
            assert!(
                matches!(read(&p), Err(AudioError::InvalidAudioData { .. })),
                "{bad} accepted"
            );
        }
    }

    #[test]
    fn float_samples_pass_through() {
        let dir = tempfile::tempdir().unwrap();
        let p = path(&dir, "f.wav");
        let mut w = WavWriter::create(&p, spec(1, 32, SampleFormat::Float)).unwrap();
        for s in [0.25f32, -0.75, 1.5] {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        assert_eq!(read(&p).unwrap().samples(), &[0.25, -0.75, 1.5]);
    }
}

/// Streaming WAV writer. Output format: **16-bit PCM WAV**.
///
/// Conversion: `round(x × 32768)` saturated to `[-32768, 32767]`, with no
/// dither. 16-bit input therefore round-trips bit-exactly. Samples outside
/// [-1.0, 1.0] (or NaN) are clamped and counted.
///
/// Data goes to a temporary sibling file that [`Pcm16Writer::finish`] syncs
/// and renames over the target. A failed or abandoned render never leaves a
/// half-written WAV behind and never touches an existing file at the target.
pub(crate) struct Pcm16Writer {
    writer: Option<hound::WavWriter<std::io::BufWriter<std::fs::File>>>,
    tmp: std::path::PathBuf,
    target: std::path::PathBuf,
    clipped: u64,
}

impl Pcm16Writer {
    pub fn create(
        target: &std::path::Path,
        channels: u16,
        sample_rate_hz: u32,
    ) -> Result<Self, AudioError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let file_name = target
            .file_name()
            .ok_or_else(|| AudioError::OutputWriteFailed {
                detail: format!("{}: not a file path", target.display()),
            })?;
        let tmp = target.with_file_name(format!(
            ".{}.tmp-{}-{}",
            file_name.to_string_lossy(),
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ));
        let spec = hound::WavSpec {
            channels,
            sample_rate: sample_rate_hz,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut this = Self {
            writer: None,
            tmp,
            target: target.to_owned(),
            clipped: 0,
        };
        this.writer =
            Some(hound::WavWriter::create(&this.tmp, spec).map_err(|e| this.fail("create", &e))?);
        Ok(this)
    }

    /// Appends whole interleaved frames.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        let w = self.writer.as_mut().expect("write after finish");
        for &x in samples {
            if !(-1.0..=1.0).contains(&x) {
                self.clipped += 1;
            }
            if let Err(e) = w.write_sample(to_i16(x)) {
                return Err(self.fail("write", &e));
            }
        }
        Ok(())
    }

    /// Finalizes the header, syncs and moves the file into place. Returns the
    /// number of clamped samples.
    pub fn finish(mut self) -> Result<u64, AudioError> {
        let w = self.writer.take().expect("finish called once");
        w.finalize().map_err(|e| self.fail("finalize", &e))?;
        std::fs::File::open(&self.tmp)
            .and_then(|f| f.sync_all())
            .map_err(|e| self.fail("sync", &e))?;
        std::fs::rename(&self.tmp, &self.target).map_err(|e| self.fail("rename", &e))?;
        Ok(self.clipped)
    }

    fn fail(&self, what: &str, e: &dyn std::fmt::Display) -> AudioError {
        AudioError::OutputWriteFailed {
            detail: format!("{}: {what}: {e}", self.target.display()),
        }
    }
}

impl Drop for Pcm16Writer {
    /// Removes the temporary file unless `finish` moved it into place.
    fn drop(&mut self) {
        drop(self.writer.take());
        if self.tmp.exists() {
            let _ = std::fs::remove_file(&self.tmp);
        }
    }
}

/// Writes a whole buffer. Test convenience.
#[cfg(test)]
pub(crate) fn write_pcm16(path: &std::path::Path, buf: &AudioBuffer) -> Result<u64, AudioError> {
    let mut w = Pcm16Writer::create(path, buf.channels(), buf.sample_rate_hz())?;
    w.write(buf.samples())?;
    w.finish()
}

fn to_i16(x: f32) -> i16 {
    // NaN saturates to 0 through `as`. The bounds keep ±inf finite.
    (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

#[cfg(test)]
mod write_tests {
    use super::*;

    #[test]
    fn conversion_saturates_and_handles_nan() {
        assert_eq!(to_i16(0.0), 0);
        assert_eq!(to_i16(-1.0), i16::MIN);
        assert_eq!(to_i16(1.0), i16::MAX);
        assert_eq!(to_i16(5.0), i16::MAX);
        assert_eq!(to_i16(f32::NEG_INFINITY), i16::MIN);
        assert_eq!(to_i16(f32::NAN), 0);
        assert_eq!(to_i16(0.5), 16_384);
    }

    #[test]
    fn writes_and_counts_clipping() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("o.wav");
        let b = AudioBuffer::new(vec![0.5, -2.0, 0.25, f32::NAN], 2, 8_000);
        assert_eq!(write_pcm16(&p, &b).unwrap(), 2);
        let back = read(p.to_str().unwrap()).unwrap();
        assert_eq!(back.samples(), &[0.5, -1.0, 0.25, 0.0]);
        // No temporary files left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn abandoned_writer_leaves_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("o.wav");
        std::fs::write(&p, b"previous").unwrap();
        let mut w = Pcm16Writer::create(&p, 1, 8_000).unwrap();
        w.write(&[0.1, 0.2]).unwrap();
        drop(w);
        assert_eq!(std::fs::read(&p).unwrap(), b"previous");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_directory_is_output_write_failed() {
        let b = AudioBuffer::new(vec![0.0], 1, 8_000);
        let err = write_pcm16(std::path::Path::new("/no/such/dir/o.wav"), &b).unwrap_err();
        assert!(matches!(err, AudioError::OutputWriteFailed { .. }));
    }
}
