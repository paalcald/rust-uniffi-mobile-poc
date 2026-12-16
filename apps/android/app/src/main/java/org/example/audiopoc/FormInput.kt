package org.example.audiopoc

import org.example.audiocore.AudioException
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import java.util.Locale

/**
 * Pure UI logic: parsing form input and formatting values for display.
 * It has no Android or native dependencies, so it is unit-tested on the JVM
 * (see `app/src/test`).
 */
object FormInput {
    /** User input that cannot be sent to Rust. The message is shown as is. */
    class Invalid(message: String) : Exception(message)

    /** "1.5" or "1,5" seconds → 1500 ms. Rust checks the range itself. */
    fun parseSecondsToMs(text: String, field: String): ULong {
        val seconds = text.trim().replace(',', '.').toDoubleOrNull()
        if (seconds == null || !seconds.isFinite() || seconds < 0) {
            throw Invalid("$field: enter a number of seconds ≥ 0")
        }
        // Round to the nearest ms. Math.round saturates huge values, and Rust then rejects them.
        return Math.round(seconds * 1000).toULong()
    }

    /** A decimal number with either separator. Rust checks the range itself. */
    fun parseNumber(text: String, field: String): Float {
        val v = text.trim().replace(',', '.').toFloatOrNull()
        if (v == null || !v.isFinite()) throw Invalid("$field: enter a number")
        return v
    }

    /** 3250 ms → "3.250" (always '.', so the value parses back exactly). */
    fun formatSeconds(ms: ULong): String = String.format(Locale.ROOT, "%.3f", ms.toLong() / 1000.0)

    /** e.g. "48.0 kHz · Stereo · 24-bit" or "44.1 kHz · Mono · 32-bit float". */
    fun formatLabel(info: TrackInfo): String {
        val khz = String.format(Locale.ROOT, "%.1f", info.sampleRateHz.toInt() / 1000.0)
        val layout = if (info.channels.toInt() == 1) "Mono" else "Stereo"
        val depth = "${info.bitsPerSample}-bit" + if (info.isFloat) " float" else ""
        return "$khz kHz · $layout · $depth"
    }

    /** The bit depth `MATCH_SOURCE` resolves to. This mirrors Rust's `PcmBits::matching`. */
    fun matchSourceBits(info: TrackInfo): Int =
        if (!info.isFloat && info.bitsPerSample.toInt() <= 16) 16 else 24

    fun formatOptionLabel(format: OutputFormat, info: TrackInfo?): String = when (format) {
        OutputFormat.MATCH_SOURCE ->
            "Match source" + (info?.let { " (${matchSourceBits(it)}-bit)" } ?: "")
        OutputFormat.PCM16 -> "16-bit PCM"
        OutputFormat.PCM24 -> "24-bit PCM"
    }

    /** "photo.wav" → "photo-edited.wav". */
    fun exportName(source: String?): String =
        (source?.substringBeforeLast('.')?.ifBlank { null } ?: "audio") + "-edited.wav"

    /** e.g. "3.000 s · 24-bit · rendered in 5 ms". The time is left out when [elapsedMs] is null. */
    fun renderSummary(info: RenderInfo, elapsedMs: Long?): String =
        "${formatSeconds(info.durationMs)} s · ${info.bitsPerSample}-bit" +
            (elapsedMs?.let { " · rendered in $it ms" } ?: "") +
            if (info.clippedSamples > 0u) " · ${info.clippedSamples} samples clipped" else ""

    fun describe(e: AudioException): String = when (e) {
        is AudioException.FileNotFound -> "File not found: ${e.detail}"
        is AudioException.UnsupportedFormat -> "Unsupported format: ${e.detail}"
        is AudioException.InvalidAudioData -> "Invalid audio data: ${e.detail}"
        is AudioException.DurationLimitExceeded -> "Too long: ${e.detail}"
        is AudioException.UnsupportedChannelCount -> "Unsupported channels: ${e.detail}"
        is AudioException.InvalidTrimRange -> "Invalid trim: ${e.detail}"
        is AudioException.InvalidFilterSettings -> "Invalid filter: ${e.detail}"
        is AudioException.OutputWriteFailed -> "Write failed: ${e.detail}"
        is AudioException.Cancelled -> "Cancelled: ${e.detail}"
    }
}
