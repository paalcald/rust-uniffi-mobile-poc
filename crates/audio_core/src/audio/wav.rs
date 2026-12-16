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

use std::fs::File;
use std::io::{BufWriter, Read, Seek};
use std::path::{Path, PathBuf};

use crate::audio::buffer::AudioBuffer;
use crate::error::AudioError;
use crate::limits;
use crate::units::{Channels, Frames, SampleRate};

/// How the source file stored its samples. Used to resolve "match source"
/// output.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Encoding {
    pub bits: u16,
    pub float: bool,
}

/// Output sample formats.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PcmBits {
    Sixteen,
    TwentyFour,
}

impl PcmBits {
    pub fn bits(self) -> u16 {
        match self {
            PcmBits::Sixteen => 16,
            PcmBits::TwentyFour => 24,
        }
    }

    /// The output format that keeps the source's resolution: 8- and 16-bit
    /// integer sources give 16-bit output, and 24/32-bit integer or float
    /// sources give 24-bit output.
    pub fn matching(source: Encoding) -> Self {
        if !source.float && source.bits <= 16 {
            PcmBits::Sixteen
        } else {
            PcmBits::TwentyFour
        }
    }
}

/// Opens, validates and fully decodes a WAV file.
pub(crate) fn read(path: &str) -> Result<(AudioBuffer, Encoding), AudioError> {
    let reader = hound::WavReader::open(path).map_err(|e| AudioError::from_read(e, path))?;
    let header = Header::read(path, &reader)?;
    let encoding = header.encoding;
    Ok((decode(reader, header)?, encoding))
}

/// A WAV header that passed every check: supported encoding, tightly packed
/// samples, mono/stereo, supported rate, at least 1 ms, and within the
/// duration and memory limits. Only [`Header::read`] builds one, and
/// [`decode`] requires one, so an unvalidated file can't be decoded.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Header {
    channels: Channels,
    rate: SampleRate,
    frames: Frames,
    encoding: Encoding,
}

impl Header {
    fn read<R: Read>(path: &str, reader: &hound::WavReader<R>) -> Result<Self, AudioError> {
        let spec = reader.spec();

        let encoding = match (spec.sample_format, spec.bits_per_sample) {
            (hound::SampleFormat::Int, bits @ (8 | 16 | 24 | 32)) => {
                Encoding { bits, float: false }
            }
            (hound::SampleFormat::Float, 32) => Encoding {
                bits: 32,
                float: true,
            },
            (fmt, bits) => {
                return Err(AudioError::UnsupportedFormat {
                    detail: format!("{fmt:?} {bits}-bit samples"),
                });
            }
        };
        let channels = Channels::new(spec.channels)?;
        let rate = SampleRate::new(spec.sample_rate)?;
        check_container(path, channels, encoding)?;

        // hound's `duration()` is the frame count declared by the data-chunk header.
        let declared = u64::from(reader.duration());
        // The public API works in whole milliseconds, so a usable track needs
        // at least 1 ms: then its duration is >= 1 ms, and the whole track is
        // always a valid trim range.
        if declared * 1000 < u64::from(rate.hz()) {
            return Err(AudioError::InvalidAudioData {
                detail: format!("{declared} frames is shorter than 1 ms"),
            });
        }
        let max_frames = limits::MAX_DURATION_SECONDS * u64::from(rate.hz());
        if declared > max_frames {
            return Err(AudioError::DurationLimitExceeded {
                detail: format!(
                    "{} ms exceeds the {} s limit",
                    declared * 1000 / u64::from(rate.hz()),
                    limits::MAX_DURATION_SECONDS
                ),
            });
        }
        let bytes = declared * channels.count() as u64 * size_of::<f32>() as u64;
        if bytes > limits::MAX_DECODED_BYTES {
            return Err(AudioError::DurationLimitExceeded {
                detail: format!(
                    "{bytes} bytes of decoded audio exceeds the {} byte memory budget",
                    limits::MAX_DECODED_BYTES
                ),
            });
        }
        // Bounded by the duration limit, so this always fits.
        let frames = Frames::new(usize::try_from(declared).expect("bounded by duration limit"));
        Ok(Self {
            channels,
            rate,
            frames,
            encoding,
        })
    }
}

/// Rejects sample containers wider than the sample, e.g. 24-bit samples in
/// 4-byte containers (WAVE_FORMAT_EXTENSIBLE). The spec stores those
/// MSB-justified, but hound 3.5 reads the low three bytes, which would turn
/// valid files into full-scale noise. hound doesn't expose the container
/// size, so `block_align` is read from the `fmt ` chunk directly.
fn check_container(path: &str, channels: Channels, encoding: Encoding) -> Result<(), AudioError> {
    let block_align = fmt_block_align(path).ok_or_else(|| AudioError::InvalidAudioData {
        detail: format!("{path}: no readable fmt chunk"),
    })?;
    let packed = channels.as_u16() * encoding.bits.div_ceil(8);
    if block_align != packed {
        return Err(AudioError::UnsupportedFormat {
            detail: format!(
                "{}-bit samples in {}-byte containers (only tightly packed samples are supported)",
                encoding.bits,
                block_align / channels.as_u16()
            ),
        });
    }
    Ok(())
}

/// `block_align` from the first `fmt ` chunk of a RIFF/WAVE file.
fn fmt_block_align(path: &str) -> Option<u16> {
    use std::io::{BufReader, SeekFrom};
    let mut f = BufReader::new(File::open(path).ok()?);
    let mut riff = [0u8; 12];
    f.read_exact(&mut riff).ok()?;
    if &riff[0..4] != b"RIFF" || &riff[8..12] != b"WAVE" {
        return None;
    }
    loop {
        let mut head = [0u8; 8];
        f.read_exact(&mut head).ok()?;
        let size = u32::from_le_bytes(head[4..8].try_into().ok()?);
        if &head[0..4] == b"fmt " {
            let mut fmt = [0u8; 14];
            f.read_exact(&mut fmt).ok()?;
            return Some(u16::from_le_bytes([fmt[12], fmt[13]]));
        }
        // Chunks are padded to an even size.
        f.seek(SeekFrom::Current(i64::from(size) + i64::from(size & 1)))
            .ok()?;
    }
}

fn decode<R: Read + Seek>(
    mut reader: hound::WavReader<R>,
    header: Header,
) -> Result<AudioBuffer, AudioError> {
    let len = header.channels.samples_in(header.frames);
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
    let frames = header.frames.get();
    let truncated = |e: hound::Error| AudioError::InvalidAudioData {
        detail: format!("data chunk shorter than the {frames} frames its header declares: {e}"),
    };

    if header.encoding.float {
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
    } else {
        let scale = 1.0 / (1u64 << (header.encoding.bits - 1)) as f32;
        for s in reader.samples::<i32>() {
            samples.push(s.map_err(truncated)? as f32 * scale);
        }
    }

    if samples.len() != len {
        return Err(AudioError::InvalidAudioData {
            detail: format!("decoded {} samples, header declares {len}", samples.len()),
        });
    }

    Ok(AudioBuffer::new(samples, header.channels, header.rate))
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
        // frame 0: L=-32768 R=16384, frame 1: L=0 R=32767, then silence to 1 ms.
        for s in [i16::MIN, 16_384, 0, i16::MAX].into_iter().chain([0; 12]) {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();

        let (b, enc) = read(&p).unwrap();
        assert_eq!(
            enc,
            Encoding {
                bits: 16,
                float: false
            }
        );
        assert_eq!(b.channels(), Channels::Stereo);
        assert_eq!(b.frames(), Frames::new(8));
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
            for s in [min, max].into_iter().chain([0; 6]) {
                w.write_sample(s).unwrap();
            }
            w.finalize().unwrap();
            let (b, _) = read(&p).unwrap();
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
            for s in [0.1, bad, 0.2].into_iter().chain([0.0; 5]) {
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
    fn rejects_24_bit_samples_in_4_byte_containers() {
        let dir = tempfile::tempdir().unwrap();
        let p = path(&dir, "24in32.wav");
        let spec_ex = hound::WavSpecEx {
            spec: spec(2, 24, SampleFormat::Int),
            bytes_per_sample: 4,
        };
        let file = std::io::BufWriter::new(std::fs::File::create(&p).unwrap());
        let mut w = hound::WavWriter::new_with_spec_ex(file, spec_ex).unwrap();
        for s in [1_000, -1_000, 2_000, -2_000] {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        let err = read(&p).unwrap_err();
        assert!(
            matches!(err, AudioError::UnsupportedFormat { ref detail } if detail.contains("4-byte")),
            "{err:?}"
        );
    }

    #[test]
    fn fmt_block_align_skips_leading_chunks() {
        // RIFF, WAVE, a 3-byte (padded) "junk" chunk, then fmt.
        let mut b = b"RIFF\0\0\0\0WAVEjunk\x03\0\0\0abc\0fmt \x10\0\0\0".to_vec();
        b.extend_from_slice(&[1, 0, 2, 0, 0x40, 0x1f, 0, 0, 0, 0, 0, 0, 4, 0, 16, 0]);
        let dir = tempfile::tempdir().unwrap();
        let p = path(&dir, "j.wav");
        std::fs::write(&p, &b).unwrap();
        assert_eq!(fmt_block_align(&p), Some(4));
    }

    #[test]
    fn float_samples_pass_through() {
        let dir = tempfile::tempdir().unwrap();
        let p = path(&dir, "f.wav");
        let mut w = WavWriter::create(&p, spec(1, 32, SampleFormat::Float)).unwrap();
        for s in [0.25f32, -0.75, 1.5].into_iter().chain([0.0; 5]) {
            w.write_sample(s).unwrap();
        }
        w.finalize().unwrap();
        let (b, enc) = read(&p).unwrap();
        assert_eq!(
            enc,
            Encoding {
                bits: 32,
                float: true
            }
        );
        assert_eq!(&b.samples()[..3], &[0.25, -0.75, 1.5]);
    }
}

/// Streaming WAV writer for **16- or 24-bit PCM WAV**.
///
/// Conversion: `round(x × 2^(bits-1))` saturated to the integer range, with
/// no dither. Input at the same bit depth therefore round-trips bit-exactly.
/// Samples outside [-1.0, 1.0] (or NaN) are clamped and counted.
///
/// Lifecycle as a typestate: [`PcmWriter::create`] → any number of
/// [`PcmWriter::write`] → [`PcmWriter::finish`], which consumes the writer,
/// so nothing can be written after finishing. Data goes to a temporary
/// sibling file. Only `finish` syncs it and renames it over the target, and
/// dropping the writer at any earlier point deletes it ([`TempPath`]). A
/// failed or abandoned render never leaves a half-written WAV behind and
/// never touches an existing file at the target.
pub(crate) struct PcmWriter {
    // Field order is drop order: the WAV writer closes the file before the
    // guard deletes it.
    writer: hound::WavWriter<BufWriter<File>>,
    tmp: TempPath,
    target: PathBuf,
    bits: PcmBits,
    clipped: u64,
}

impl PcmWriter {
    pub fn create(
        target: &Path,
        channels: Channels,
        rate: SampleRate,
        bits: PcmBits,
    ) -> Result<Self, AudioError> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static COUNTER: AtomicU64 = AtomicU64::new(0);

        let file_name = target
            .file_name()
            .ok_or_else(|| fail(target, "not a file path", &"missing file name"))?;
        let tmp = TempPath(Some(target.with_file_name(format!(
            ".{}.tmp-{}-{}",
            file_name.to_string_lossy(),
            std::process::id(),
            COUNTER.fetch_add(1, Ordering::Relaxed)
        ))));
        let spec = hound::WavSpec {
            channels: channels.as_u16(),
            sample_rate: rate.hz(),
            bits_per_sample: bits.bits(),
            sample_format: hound::SampleFormat::Int,
        };
        let writer =
            hound::WavWriter::create(tmp.path(), spec).map_err(|e| fail(target, "create", &e))?;
        Ok(Self {
            writer,
            tmp,
            target: target.to_owned(),
            bits,
            clipped: 0,
        })
    }

    /// Appends whole interleaved frames.
    pub fn write(&mut self, samples: &[f32]) -> Result<(), AudioError> {
        for &x in samples {
            if !(-1.0..=1.0).contains(&x) {
                self.clipped += 1;
            }
            match self.bits {
                PcmBits::Sixteen => self.writer.write_sample(to_i16(x)),
                PcmBits::TwentyFour => self.writer.write_sample(to_i24(x)),
            }
            .map_err(|e| fail(&self.target, "write", &e))?;
        }
        Ok(())
    }

    /// Finalizes the header, syncs and moves the file into place. Returns the
    /// number of clamped samples.
    pub fn finish(self) -> Result<u64, AudioError> {
        let Self {
            writer,
            tmp,
            target,
            clipped,
            ..
        } = self;
        writer
            .finalize()
            .map_err(|e| fail(&target, "finalize", &e))?;
        File::open(tmp.path())
            .and_then(|f| f.sync_all())
            .map_err(|e| fail(&target, "sync", &e))?;
        tmp.persist(&target)
            .map_err(|e| fail(&target, "rename", &e))?;
        Ok(clipped)
    }
}

fn fail(target: &Path, what: &str, e: &dyn std::fmt::Display) -> AudioError {
    AudioError::OutputWriteFailed {
        detail: format!("{}: {what}: {e}", target.display()),
    }
}

/// Owns a temporary file path and deletes the file on drop, unless
/// [`TempPath::persist`] renamed it into place. The `Option` is empty only
/// after a successful persist.
struct TempPath(Option<PathBuf>);

impl TempPath {
    fn path(&self) -> &Path {
        self.0.as_deref().expect("present until persisted")
    }

    fn persist(mut self, target: &Path) -> std::io::Result<()> {
        std::fs::rename(self.path(), target)?;
        self.0 = None;
        Ok(())
    }
}

impl Drop for TempPath {
    fn drop(&mut self) {
        if let Some(p) = self.0.take() {
            let _ = std::fs::remove_file(p);
        }
    }
}

/// Writes a whole buffer. Test convenience.
#[cfg(test)]
pub(crate) fn write_pcm(path: &Path, buf: &AudioBuffer, bits: PcmBits) -> Result<u64, AudioError> {
    let mut w = PcmWriter::create(path, buf.channels(), buf.rate(), bits)?;
    w.write(buf.samples())?;
    w.finish()
}

fn to_i16(x: f32) -> i16 {
    // NaN saturates to 0 through `as`. The bounds keep ±inf finite.
    (x * 32_768.0).round().clamp(-32_768.0, 32_767.0) as i16
}

fn to_i24(x: f32) -> i32 {
    // In f64: 2^23 × x is exact, and the 24-bit bounds are representable.
    // NaN saturates to 0 through `as`.
    const FULL: f64 = 8_388_608.0; // 2^23
    (f64::from(x) * FULL).round().clamp(-FULL, FULL - 1.0) as i32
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
    fn conversion_24bit_saturates_and_handles_nan() {
        assert_eq!(to_i24(0.0), 0);
        assert_eq!(to_i24(-1.0), -8_388_608);
        assert_eq!(to_i24(1.0), 8_388_607);
        assert_eq!(to_i24(3.0), 8_388_607);
        assert_eq!(to_i24(f32::NEG_INFINITY), -8_388_608);
        assert_eq!(to_i24(f32::NAN), 0);
        assert_eq!(to_i24(0.5), 4_194_304);
        // Smallest 24-bit step survives.
        assert_eq!(to_i24(1.0 / 8_388_608.0), 1);
    }

    #[test]
    fn writes_24bit_header_and_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("o24.wav");
        let vals = [-1.0, 0.5, 1.0 / 8_388_608.0, -3.0 / 8_388_608.0];
        let mut samples = vals.to_vec();
        samples.resize(2 * 96, 0.0); // 1 ms at 96 kHz
        let b = AudioBuffer::new(samples, Channels::Stereo, SampleRate::new(96_000).unwrap());
        assert_eq!(write_pcm(&p, &b, PcmBits::TwentyFour).unwrap(), 0);
        let spec = hound::WavReader::open(&p).unwrap().spec();
        assert_eq!(
            (spec.bits_per_sample, spec.sample_format),
            (24, hound::SampleFormat::Int)
        );
        let (back, enc) = read(p.to_str().unwrap()).unwrap();
        assert_eq!(
            enc,
            Encoding {
                bits: 24,
                float: false
            }
        );
        assert_eq!(&back.samples()[..4], &vals);
    }

    #[test]
    fn matching_output_format() {
        let m = |bits, float| PcmBits::matching(Encoding { bits, float });
        assert_eq!(m(8, false), PcmBits::Sixteen);
        assert_eq!(m(16, false), PcmBits::Sixteen);
        assert_eq!(m(24, false), PcmBits::TwentyFour);
        assert_eq!(m(32, false), PcmBits::TwentyFour);
        assert_eq!(m(32, true), PcmBits::TwentyFour);
    }

    #[test]
    fn writes_and_counts_clipping() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("o.wav");
        let mut samples = vec![0.5, -2.0, 0.25, f32::NAN];
        samples.resize(16, 0.0); // 1 ms at 8 kHz, stereo
        let b = AudioBuffer::new(samples, Channels::Stereo, SampleRate::new(8_000).unwrap());
        assert_eq!(write_pcm(&p, &b, PcmBits::Sixteen).unwrap(), 2);
        let (back, _) = read(p.to_str().unwrap()).unwrap();
        assert_eq!(&back.samples()[..4], &[0.5, -1.0, 0.25, 0.0]);
        // No temporary files left behind.
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn abandoned_writer_leaves_no_files() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("o.wav");
        std::fs::write(&p, b"previous").unwrap();
        let mut w = PcmWriter::create(
            &p,
            Channels::Mono,
            SampleRate::new(8_000).unwrap(),
            PcmBits::TwentyFour,
        )
        .unwrap();
        w.write(&[0.1, 0.2]).unwrap();
        drop(w);
        assert_eq!(std::fs::read(&p).unwrap(), b"previous");
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
    }

    #[test]
    fn missing_directory_is_output_write_failed() {
        let b = AudioBuffer::new(
            vec![0.0; 8],
            Channels::Mono,
            SampleRate::new(8_000).unwrap(),
        );
        let err = write_pcm(
            std::path::Path::new("/no/such/dir/o.wav"),
            &b,
            PcmBits::Sixteen,
        )
        .unwrap_err();
        assert!(matches!(err, AudioError::OutputWriteFailed { .. }));
    }
}
