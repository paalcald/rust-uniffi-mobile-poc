package org.example.audiopoc

import org.example.audiocore.AudioException
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Assert.assertTrue
import org.junit.Test

/** JVM unit tests for the app's pure logic. Run with `./gradlew test`. */
class FormInputTest {
    private fun info(bits: Int, float: Boolean = false, rate: UInt = 48_000u, channels: Int = 2) =
        TrackInfo(3_250uL, rate, channels.toUByte(), 156_000uL, bits.toUByte(), float)

    @Test fun parsesSecondsWithEitherSeparator() {
        assertEquals(1_500L, FormInput.parseSecondsToMs("1.5", "x"))
        assertEquals(1_500L, FormInput.parseSecondsToMs(" 1,5 ", "x"))
        assertEquals(0L, FormInput.parseSecondsToMs("0", "x"))
        assertEquals(3_250L, FormInput.parseSecondsToMs("3.250", "x"))
        assertEquals(1_235L, FormInput.parseSecondsToMs("1.2346", "x"))
    }

    @Test fun rejectsInvalidSeconds() {
        for (bad in listOf("", "abc", "-1", "NaN", "Infinity", "1.2.3")) {
            val e = assertThrows(FormInput.Invalid::class.java) { FormInput.parseSecondsToMs(bad, "Start") }
            assertTrue(bad, e.message!!.startsWith("Start:"))
        }
    }

    @Test fun formatSecondsRoundTripsThroughParse() {
        for (ms in listOf(0L, 1L, 999L, 3_250L, 60_000L)) {
            assertEquals(ms, FormInput.parseSecondsToMs(FormInput.formatSeconds(ms), "x"))
        }
    }

    @Test fun formatsTimelinePositions() {
        assertEquals("0:00.00", FormInput.formatClock(0))
        assertEquals("0:03.25", FormInput.formatClock(3_250))
        assertEquals("1:05.50", FormInput.formatClock(65_500))
    }

    @Test fun formatsTrackFacts() {
        assertEquals("48 kHz", FormInput.formatRate(48_000u))
        assertEquals("44.1 kHz", FormInput.formatRate(44_100u))
        assertEquals("Mono", FormInput.formatChannels(info(16, channels = 1)))
        assertEquals("Stereo", FormInput.formatChannels(info(16)))
        assertEquals("24-bit", FormInput.formatDepth(info(24)))
        assertEquals("32-bit float", FormInput.formatDepth(info(32, float = true)))
    }

    @Test fun formatsEffectValues() {
        assertEquals("80 Hz", FormInput.formatHz(80f))
        assertEquals("1.25 kHz", FormInput.formatHz(1_250f))
        assertEquals("1.2 kHz", FormInput.formatHz(1_200f))
        assertEquals("20 kHz", FormInput.formatHz(20_000f))
        assertEquals("-45 dB", FormInput.formatDb(-45f))
    }

    @Test fun cutoffRangeMirrorsRust() {
        assertEquals(20_000f, FormInput.maxCutoffHz(48_000u))
        assertEquals(19_845f, FormInput.maxCutoffHz(44_100u))
        assertEquals(3_600f, FormInput.maxCutoffHz(8_000u))
    }

    @Test fun cutoffSliderIsLogarithmicAndStaysInRange() {
        val max = FormInput.maxCutoffHz(48_000u)
        assertEquals(20f, FormInput.cutoffAt(0f, max))
        assertEquals(max, FormInput.cutoffAt(1f, max))
        assertEquals(632f, FormInput.cutoffAt(0.5f, max)) // geometric mean of 20 Hz and 20 kHz
        assertEquals(20f, FormInput.cutoffAt(-1f, max))
        for (hz in listOf(20f, 120f, 1_000f, 20_000f)) {
            assertEquals(hz, FormInput.cutoffAt(FormInput.positionOf(hz, max), max))
        }
    }

    @Test fun matchSourceMirrorsRustRule() {
        assertEquals(16, FormInput.matchSourceBits(info(8)))
        assertEquals(16, FormInput.matchSourceBits(info(16)))
        assertEquals(24, FormInput.matchSourceBits(info(24)))
        assertEquals(24, FormInput.matchSourceBits(info(32)))
        assertEquals(24, FormInput.matchSourceBits(info(32, float = true)))
        assertEquals("Source · 24-bit", FormInput.formatOptionLabel(OutputFormat.MATCH_SOURCE, info(24)))
        assertEquals("16-bit", FormInput.formatOptionLabel(OutputFormat.PCM16, info(24)))
    }

    @Test fun exportNameDerivesFromSource() {
        assertEquals("take 1-edited.wav", FormInput.exportName("take 1.wav"))
        assertEquals("a.b-edited.wav", FormInput.exportName("a.b.wav"))
        assertEquals("noext-edited.wav", FormInput.exportName("noext"))
        assertEquals("audio-edited.wav", FormInput.exportName(null))
        assertEquals("audio-edited.wav", FormInput.exportName(".wav"))
    }

    @Test fun renderSummaryMentionsClippingOnlyWhenPresent() {
        val clean = RenderInfo("/p", 3_000uL, 48_000u, 2u, 144_000uL, 24u, 0uL)
        assertEquals("3.000 s · 24-bit", FormInput.renderSummary(clean))
        assertTrue(FormInput.renderSummary(clean.copy(clippedSamples = 12uL)).endsWith("· 12 samples clipped"))
    }

    @Test fun describesEveryRustErrorCategory() {
        val cases = mapOf(
            AudioException.FileNotFound("d") to "File not found: d",
            AudioException.UnsupportedFormat("d") to "Unsupported format: d",
            AudioException.InvalidAudioData("d") to "Invalid audio data: d",
            AudioException.DurationLimitExceeded("d") to "Too long: d",
            AudioException.UnsupportedChannelCount("d") to "Unsupported channels: d",
            AudioException.InvalidTrimRange("d") to "Invalid clip: d",
            AudioException.InvalidFilterSettings("d") to "Invalid effect: d",
            AudioException.OutputWriteFailed("d") to "Write failed: d",
            AudioException.Cancelled("d") to "Cancelled: d",
        )
        cases.forEach { (e, text) -> assertEquals(text, FormInput.describe(e)) }
    }
}
