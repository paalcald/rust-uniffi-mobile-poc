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
        assertEquals(1_500uL, FormInput.parseSecondsToMs("1.5", "x"))
        assertEquals(1_500uL, FormInput.parseSecondsToMs(" 1,5 ", "x"))
        assertEquals(0uL, FormInput.parseSecondsToMs("0", "x"))
        assertEquals(3_250uL, FormInput.parseSecondsToMs("3.250", "x"))
    }

    @Test fun roundsSecondsToNearestMillisecond() {
        assertEquals(1_235uL, FormInput.parseSecondsToMs("1.2346", "x"))
        assertEquals(1_234uL, FormInput.parseSecondsToMs("1.2344", "x"))
    }

    @Test fun rejectsInvalidSeconds() {
        for (bad in listOf("", "abc", "-1", "NaN", "Infinity", "1.2.3")) {
            val e = assertThrows(FormInput.Invalid::class.java) { FormInput.parseSecondsToMs(bad, "Trim start") }
            assertTrue(bad, e.message!!.startsWith("Trim start:"))
        }
    }

    @Test fun parsesNumbersIncludingNegative() {
        assertEquals(-45f, FormInput.parseNumber("-45", "x"))
        assertEquals(100.5f, FormInput.parseNumber("100,5", "x"))
        assertThrows(FormInput.Invalid::class.java) { FormInput.parseNumber("hz", "Cutoff") }
        assertThrows(FormInput.Invalid::class.java) { FormInput.parseNumber("NaN", "Cutoff") }
    }

    @Test fun formatSecondsRoundTripsThroughParse() {
        for (ms in listOf(0uL, 1uL, 999uL, 3_250uL, 60_000uL)) {
            assertEquals(ms, FormInput.parseSecondsToMs(FormInput.formatSeconds(ms), "x"))
        }
        assertEquals("3.250", FormInput.formatSeconds(3_250uL))
    }

    @Test fun formatLabelShowsRateLayoutAndDepth() {
        assertEquals("48.0 kHz · Stereo · 24-bit", FormInput.formatLabel(info(24)))
        assertEquals("44.1 kHz · Mono · 16-bit", FormInput.formatLabel(info(16, rate = 44_100u, channels = 1)))
        assertEquals("48.0 kHz · Stereo · 32-bit float", FormInput.formatLabel(info(32, float = true)))
    }

    @Test fun matchSourceMirrorsRustRule() {
        assertEquals(16, FormInput.matchSourceBits(info(8)))
        assertEquals(16, FormInput.matchSourceBits(info(16)))
        assertEquals(24, FormInput.matchSourceBits(info(24)))
        assertEquals(24, FormInput.matchSourceBits(info(32)))
        assertEquals(24, FormInput.matchSourceBits(info(32, float = true)))
        assertEquals("Match source (24-bit)", FormInput.formatOptionLabel(OutputFormat.MATCH_SOURCE, info(24)))
        assertEquals("Match source", FormInput.formatOptionLabel(OutputFormat.MATCH_SOURCE, null))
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
        assertEquals("3.000 s · 24-bit · rendered in 5 ms", FormInput.renderSummary(clean, 5))
        assertEquals("3.000 s · 24-bit", FormInput.renderSummary(clean, null))
        val clipped = clean.copy(clippedSamples = 12uL)
        assertTrue(FormInput.renderSummary(clipped, 5).endsWith("· 12 samples clipped"))
    }

    @Test fun describesEveryRustErrorCategory() {
        val cases = mapOf(
            AudioException.FileNotFound("d") to "File not found: d",
            AudioException.UnsupportedFormat("d") to "Unsupported format: d",
            AudioException.InvalidAudioData("d") to "Invalid audio data: d",
            AudioException.DurationLimitExceeded("d") to "Too long: d",
            AudioException.UnsupportedChannelCount("d") to "Unsupported channels: d",
            AudioException.InvalidTrimRange("d") to "Invalid trim: d",
            AudioException.InvalidFilterSettings("d") to "Invalid filter: d",
            AudioException.OutputWriteFailed("d") to "Write failed: d",
            AudioException.Cancelled("d") to "Cancelled: d",
        )
        cases.forEach { (e, text) -> assertEquals(text, FormInput.describe(e)) }
    }
}
