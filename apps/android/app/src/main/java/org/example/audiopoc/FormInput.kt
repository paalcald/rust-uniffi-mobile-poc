package org.example.audiopoc

import org.example.audiocore.AudioException
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import java.util.Locale
import kotlin.math.ln
import kotlin.math.pow
import kotlin.math.roundToInt

/**
 * Pure UI logic: parsing typed input, mapping controls to values and
 * formatting values for display. It has no Android or native dependencies,
 * so it is unit-tested on the JVM (see `app/src/test`).
 */
object FormInput {
    /** User input that cannot be sent to Rust. The message is shown as is. */
    class Invalid(message: String) : Exception(message)

    /** "1.5" or "1,5" seconds → 1500 ms. Rust checks the range itself. */
    fun parseSecondsToMs(text: String, field: String): Long {
        val seconds = text.trim().replace(',', '.').toDoubleOrNull()
        if (seconds == null || !seconds.isFinite() || seconds < 0) {
            throw Invalid("$field: enter a number of seconds ≥ 0")
        }
        // Round to the nearest ms. Math.round saturates huge values, and Rust then rejects them.
        return Math.round(seconds * 1000)
    }

    /** 3250 ms → "3.250" (always '.', so the value parses back exactly). */
    fun formatSeconds(ms: Long): String = String.format(Locale.ROOT, "%.3f", ms / 1000.0)

    /** A timeline position: 3250 ms → "0:03.25", 65_000 ms → "1:05.00". */
    fun formatClock(ms: Long): String =
        String.format(Locale.ROOT, "%d:%05.2f", ms / 60_000, (ms % 60_000) / 1000.0)

    /** 48000 → "48 kHz", 44100 → "44.1 kHz". */
    fun formatRate(hz: UInt): String {
        val khz = hz.toInt() / 1000.0
        return if (khz % 1.0 == 0.0) "${khz.toInt()} kHz" else String.format(Locale.ROOT, "%.1f kHz", khz)
    }

    fun formatChannels(info: TrackInfo): String = if (info.channels.toInt() == 1) "Mono" else "Stereo"

    /** "24-bit", or "32-bit float". */
    fun formatDepth(info: TrackInfo): String = "${info.bitsPerSample}-bit" + if (info.isFloat) " float" else ""

    /** 80 → "80 Hz", 1250 → "1.25 kHz". */
    fun formatHz(hz: Float): String = when {
        hz < 1000f -> "${hz.roundToInt()} Hz"
        else -> String.format(Locale.ROOT, "%.2f kHz", hz / 1000f).replace(Regex("\\.?0+ kHz$"), " kHz")
    }

    fun formatDb(db: Float): String = "${db.roundToInt()} dB"

    /** The lowest high-pass cutoff Rust accepts. */
    const val MIN_CUTOFF_HZ = 20f

    /** The highest cutoff Rust accepts at [sampleRateHz]: the lower of 20 kHz and 0.45 × the rate. This mirrors Rust's `Cutoff::new`. */
    fun maxCutoffHz(sampleRateHz: UInt): Float = minOf(20_000f, 0.45f * sampleRateHz.toFloat())

    /**
     * Slider position (0..1) → cutoff, on a log scale: pitch is perceived
     * logarithmically, so 20–200 Hz gets as much travel as 2–20 kHz.
     * Rounded to whole Hz, so the label shows exactly what Rust receives.
     */
    fun cutoffAt(position: Float, maxHz: Float): Float =
        (MIN_CUTOFF_HZ * (maxHz / MIN_CUTOFF_HZ).pow(position.coerceIn(0f, 1f))).roundToInt().toFloat().coerceIn(MIN_CUTOFF_HZ, maxHz)

    /** Inverse of [cutoffAt]. */
    fun positionOf(cutoffHz: Float, maxHz: Float): Float =
        (ln(cutoffHz / MIN_CUTOFF_HZ) / ln(maxHz / MIN_CUTOFF_HZ)).coerceIn(0f, 1f)

    /** The bit depth `MATCH_SOURCE` resolves to. This mirrors Rust's `PcmBits::matching`. */
    fun matchSourceBits(info: TrackInfo): Int =
        if (!info.isFloat && info.bitsPerSample.toInt() <= 16) 16 else 24

    fun formatOptionLabel(format: OutputFormat, info: TrackInfo): String = when (format) {
        OutputFormat.MATCH_SOURCE -> "Source · ${matchSourceBits(info)}-bit"
        OutputFormat.PCM16 -> "16-bit"
        OutputFormat.PCM24 -> "24-bit"
    }

    /** "photo.wav" → "photo-edited.wav". */
    fun exportName(source: String?): String =
        (source?.substringBeforeLast('.')?.ifBlank { null } ?: "audio") + "-edited.wav"

    /** e.g. "3.000 s · 24-bit", plus a clipping note when samples were clamped. */
    fun renderSummary(info: RenderInfo): String =
        "${formatSeconds(info.durationMs.toLong())} s · ${info.bitsPerSample}-bit" +
            if (info.clippedSamples > 0u) " · ${info.clippedSamples} samples clipped" else ""

    fun describe(e: AudioException): String = when (e) {
        is AudioException.FileNotFound -> "File not found: ${e.detail}"
        is AudioException.UnsupportedFormat -> "Unsupported format: ${e.detail}"
        is AudioException.InvalidAudioData -> "Invalid audio data: ${e.detail}"
        is AudioException.DurationLimitExceeded -> "Too long: ${e.detail}"
        is AudioException.UnsupportedChannelCount -> "Unsupported channels: ${e.detail}"
        is AudioException.InvalidTrimRange -> "Invalid clip: ${e.detail}"
        is AudioException.InvalidFilterSettings -> "Invalid effect: ${e.detail}"
        is AudioException.OutputWriteFailed -> "Write failed: ${e.detail}"
        is AudioException.Cancelled -> "Cancelled: ${e.detail}"
    }
}
