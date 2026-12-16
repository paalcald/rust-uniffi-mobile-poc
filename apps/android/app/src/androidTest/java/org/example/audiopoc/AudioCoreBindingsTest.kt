package org.example.audiopoc

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import org.example.audiocore.AudioException
import org.example.audiocore.AudioTrack
import org.example.audiocore.EffectSection
import org.example.audiocore.HighPassSettings
import org.example.audiocore.NoiseGateSettings
import org.example.audiocore.OutputFormat
import org.example.audiocore.coreVersion
import org.example.audiocore.maxEffectSections
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/**
 * Exercises the generated Kotlin bindings against the real native library
 * on the device: the UniFFI boundary itself, not the DSP (Rust tests cover
 * the DSP on the desktop).
 */
@RunWith(AndroidJUnit4::class)
class AudioCoreBindingsTest {
    private lateinit var dir: File

    @Before fun setUp() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        dir = File(ctx.noBackupFilesDir, "bindings-test").apply { deleteRecursively(); mkdirs() }
    }

    @After fun tearDown() {
        dir.deleteRecursively()
    }

    private fun wav(name: String, channels: Int, rate: Int, bits: Int, samples: IntArray) =
        File(dir, name).also { TestWav.write(it, channels, rate, bits, samples) }

    @Test fun libraryLoadsAndReportsVersion() {
        assertTrue(coreVersion().matches(Regex("""\d+\.\d+\.\d+""")))
    }

    @Test fun loadReturnsMetadataAcrossTheBoundary() {
        val f = wav("s.wav", 2, 44_100, 24, IntArray(2 * 44_144))
        AudioTrack.load(f.path).use { t ->
            val i = t.info()
            assertEquals(1_000uL, i.durationMs) // 1000.997 ms rounded down
            assertEquals(44_100u, i.sampleRateHz)
            assertEquals(2.toUByte(), i.channels)
            assertEquals(44_144uL, i.frameCount)
            assertEquals(24.toUByte(), i.bitsPerSample)
            assertEquals(false, i.isFloat)
        }
    }

    @Test fun everyErrorCategoryArrivesAsItsKotlinSubclass() {
        assertThrows(AudioException.FileNotFound::class.java) { AudioTrack.load(File(dir, "missing.wav").path) }
        val junk = File(dir, "junk.wav").apply { writeText("not a wav") }
        assertThrows(AudioException.InvalidAudioData::class.java) { AudioTrack.load(junk.path) }
        val threeCh = wav("c3.wav", 3, 8_000, 16, IntArray(30))
        assertThrows(AudioException.UnsupportedChannelCount::class.java) { AudioTrack.load(threeCh.path) }
        val tooLong = wav("long.wav", 1, 8_000, 8, IntArray(61 * 8_000))
        assertThrows(AudioException.DurationLimitExceeded::class.java) { AudioTrack.load(tooLong.path) }
        val lowRate = wav("lo.wav", 1, 4_000, 16, IntArray(10))
        assertThrows(AudioException.UnsupportedFormat::class.java) { AudioTrack.load(lowRate.path) }

        val ok = wav("ok.wav", 1, 8_000, 16, IntArray(8_000))
        AudioTrack.load(ok.path).use { t ->
            val e = assertThrows(AudioException.InvalidTrimRange::class.java) { t.setTrim(500uL, 2_000uL) }
            assertTrue(e.detail.contains("past the track end"))
            assertThrows(AudioException.InvalidFilterSettings::class.java) {
                t.setEffectSections(listOf(EffectSection(0uL, 500uL, highPass = HighPassSettings(5f))))
            }
            assertThrows(AudioException.InvalidFilterSettings::class.java) {
                t.setEffectSections(listOf(EffectSection(0uL, 500uL, noiseGate = NoiseGateSettings(10f))))
            }
            val overlap = assertThrows(AudioException.InvalidFilterSettings::class.java) {
                val gate = NoiseGateSettings(-40f)
                t.setEffectSections(listOf(EffectSection(0uL, 600uL, noiseGate = gate), EffectSection(500uL, 900uL, noiseGate = gate)))
            }
            assertTrue(overlap.detail, overlap.detail.contains("overlap"))
            assertThrows(AudioException.OutputWriteFailed::class.java) {
                t.renderToFile(ok.path, OutputFormat.MATCH_SOURCE)
            }
            assertThrows(AudioException.OutputWriteFailed::class.java) {
                t.renderToFile(File(dir, "no/such/dir/o.wav").path, OutputFormat.PCM16)
            }
        }
    }

    @Test fun sectionLimitComesFromRustAndIsEnforcedThere() {
        val max = maxEffectSections().toInt()
        val src = wav("many.wav", 1, 48_000, 16, TestWav.sine(440.0, 0.5, (max + 1) / 1000.0 + 0.1, 48_000, 16, channels = 1))
        val gate = NoiseGateSettings(-40f)
        fun sections(n: Int) = List(n) { EffectSection(it.toULong(), it.toULong() + 1uL, noiseGate = gate) }
        AudioTrack.load(src.absolutePath).use { t ->
            t.setEffectSections(sections(max))
            assertThrows(AudioException.InvalidFilterSettings::class.java) { t.setEffectSections(sections(max + 1)) }
        }
    }

    @Test fun twentyFourBitRoundTripsBitExactlyThroughTheBindings() {
        val input = TestWav.sine(997.0, 0.5, 0.25, 48_000, 24)
        val src = wav("s24.wav", 2, 48_000, 24, input)
        AudioTrack.load(src.path).use { t ->
            val out = File(dir, "o.wav")
            val r = t.renderToFile(out.path, OutputFormat.MATCH_SOURCE)
            assertEquals(24.toUByte(), r.bitsPerSample)
            assertEquals(out.path, r.outputPath)
            val parsed = TestWav.read(out)
            assertEquals(24, parsed.bits)
            assertArrayEquals(input, parsed.samples)
        }
    }

    @Test fun outputFormatOptionsResolveAsDocumented() {
        val src16 = wav("s16.wav", 1, 8_000, 16, IntArray(800) { it - 400 })
        AudioTrack.load(src16.path).use { t ->
            assertEquals(16.toUByte(), t.renderToFile(File(dir, "a.wav").path, OutputFormat.MATCH_SOURCE).bitsPerSample)
            val r24 = t.renderToFile(File(dir, "b.wav").path, OutputFormat.PCM24)
            assertEquals(24.toUByte(), r24.bitsPerSample)
            // 16 → 24-bit widening is exact (shift by 8).
            assertArrayEquals(IntArray(800) { (it - 400) shl 8 }, TestWav.read(File(dir, "b.wav")).samples)
        }
    }

    @Test fun settingsAndTrimAreAppliedByRender() {
        val src = wav("t.wav", 2, 48_000, 16, TestWav.sine(440.0, 0.5, 2.0, 48_000, 16))
        AudioTrack.load(src.path).use { t ->
            t.setTrim(250uL, 1_250uL)
            t.setEffectSections(
                listOf(
                    EffectSection(0uL, 500uL, highPass = HighPassSettings(80f)),
                    EffectSection(500uL, 2_000uL, noiseGate = NoiseGateSettings(-50f)),
                ),
            )
            val r = t.renderToFile(File(dir, "o.wav").path, OutputFormat.PCM16)
            assertEquals(48_000uL, r.frameCount)
            assertEquals(1_000uL, r.durationMs)
            assertEquals(0uL, r.clippedSamples)
            t.clearTrim()
            assertEquals(96_000uL, t.renderToFile(File(dir, "o.wav").path, OutputFormat.PCM16).frameCount)
        }
    }

    @Test fun waveformSummaryCrossesTheBoundary() {
        // 1 s mono: 0.5 s silence, then a ±0.5 square wave.
        val samples = IntArray(8_000) { i -> if (i < 4_000) 0 else if (i % 2 == 0) 16_384 else -16_384 }
        AudioTrack.load(wav("w.wav", 1, 8_000, 16, samples).path).use { t ->
            val w = t.waveform(4u)
            assertEquals(listOf(0f, 0f, -0.5f, -0.5f), w.mins)
            assertEquals(listOf(0f, 0f, 0.5f, 0.5f), w.maxs)
            // Clamped, not rejected: never more buckets than frames.
            assertEquals(8_000, t.waveform(UInt.MAX_VALUE).mins.size)
            assertEquals(1, t.waveform(0u).maxs.size)
        }
    }

    @Test fun concurrentRendersOnOneTrackAreSafe() {
        val src = wav("c.wav", 2, 48_000, 16, TestWav.sine(440.0, 0.5, 1.0, 48_000, 16))
        AudioTrack.load(src.path).use { t ->
            val pool = Executors.newFixedThreadPool(4)
            val jobs = (0 until 8).map { i ->
                pool.submit<ULong> {
                    if (i % 2 == 0) t.setTrim(0uL, 500uL) else t.clearTrim()
                    t.renderToFile(File(dir, "o$i.wav").path, OutputFormat.PCM24).frameCount
                }
            }
            val frames = jobs.map { it.get(30, TimeUnit.SECONDS) }
            pool.shutdown()
            // Each render used a consistent snapshot: either the trimmed or the full length.
            assertTrue(frames.toString(), frames.all { it == 24_000uL || it == 48_000uL })
        }
    }

    @Test fun closedTrackCannotBeUsed() {
        val f = wav("x.wav", 1, 8_000, 16, IntArray(80))
        val t = AudioTrack.load(f.path)
        t.close()
        assertThrows(IllegalStateException::class.java) { t.info() }
    }
}
