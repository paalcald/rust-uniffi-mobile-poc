package org.example.audiopoc

import android.app.Application
import android.media.MediaPlayer
import android.net.Uri
import android.os.SystemClock
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.example.audiocore.AudioException
import org.example.audiocore.AudioTrack
import org.example.audiocore.HighPassSettings
import org.example.audiocore.NoiseGateSettings
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import java.io.File

private const val TAG = "AudioPoC"

/** Everything the screen shows. Text fields hold raw user input. */
data class UiState(
    val fileName: String? = null,
    val info: TrackInfo? = null,
    val trimStart: String = "",
    val trimEnd: String = "",
    val highPassEnabled: Boolean = false,
    val cutoffHz: String = "100",
    val gateEnabled: Boolean = false,
    val thresholdDb: String = "-45",
    val busy: Boolean = false,
    /** Set only while the preview file matches the current settings. */
    val preview: RenderInfo? = null,
    val playing: Boolean = false,
    val status: String = "Ready",
    val isError: Boolean = false,
)

/**
 * Owns the Rust [AudioTrack] and the preview player.
 *
 * All Rust calls run on [rust], a single-threaded view of the IO dispatcher,
 * so they never run concurrently and never block the UI thread. That is the
 * "one operation at a time per track" contract.
 */
class AudioViewModel(app: Application) : AndroidViewModel(app) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private val rust = Dispatchers.IO.limitedParallelism(1)
    @Volatile private var track: AudioTrack? = null
    private var player: MediaPlayer? = null

    private val cache get() = getApplication<Application>().cacheDir
    private val previewFile get() = File(cache, "preview/preview.wav")
    private val exportFile get() = File(cache, "export/export.wav")

    // ---- user edits (UI thread) ------------------------------------------

    /** Applies an edit to the form. Any edit invalidates the preview. */
    fun edit(change: (UiState) -> UiState) {
        stopPlayback()
        _state.update { change(it).copy(preview = null) }
    }

    // ---- actions ---------------------------------------------------------

    fun load(uri: Uri) = run("Loading…") {
        val ctx = getApplication<Application>()
        val name = runCatching { Staging.displayName(ctx, uri) }.getOrDefault("selected file")
        val staged = Staging.stage(ctx, uri)
        val newTrack = AudioTrack.load(staged.absolutePath)
        val info = newTrack.info()
        Log.i(TAG, "Loaded $name: $info")
        track?.close()
        track = newTrack
        previewFile.delete()
        _state.update {
            it.copy(
                fileName = name,
                info = info,
                trimStart = "0",
                trimEnd = formatSeconds(info.durationMs),
                preview = null,
            )
        }
        "Loaded $name"
    }

    fun renderPreview() = run("Rendering preview…") {
        val t = requireTrack()
        applySettings(t)
        previewFile.parentFile!!.mkdirs()
        val (info, ms) = timed { t.renderToFile(previewFile.absolutePath) }
        Log.i(TAG, "Preview rendered in $ms ms: $info")
        _state.update { it.copy(preview = info) }
        "Preview ready · rendered in $ms ms" + clippedNote(info)
    }

    fun export(destination: Uri) = run("Exporting…") {
        val t = requireTrack()
        applySettings(t)
        exportFile.parentFile!!.mkdirs()
        try {
            val (info, ms) = timed { t.renderToFile(exportFile.absolutePath) }
            Staging.copyToUri(getApplication(), exportFile, destination)
            Log.i(TAG, "Exported in $ms ms: $info")
            "Exported ${formatSeconds(info.durationMs)} s · rendered in $ms ms" + clippedNote(info)
        } finally {
            exportFile.delete()
        }
    }

    fun togglePlayback() {
        if (_state.value.playing) {
            stopPlayback()
            return
        }
        if (_state.value.preview == null) return
        try {
            player = MediaPlayer().apply {
                setDataSource(previewFile.absolutePath)
                setOnCompletionListener {
                    stopPlayback()
                    _state.update { it.copy(status = "Preview finished") }
                }
                prepare()
                start()
            }
            _state.update { it.copy(playing = true, status = "Playing preview", isError = false) }
        } catch (e: Exception) {
            Log.e(TAG, "Playback failed", e)
            stopPlayback()
            _state.update { it.copy(status = "Playback failed: ${e.message}", isError = true) }
        }
    }

    // ---- internals -------------------------------------------------------

    private fun stopPlayback() {
        player?.release()
        player = null
        _state.update { it.copy(playing = false) }
    }

    /** Runs [block] on the Rust dispatcher and reports its result as the status. */
    private fun run(progress: String, block: suspend () -> String) {
        if (_state.value.busy) return
        stopPlayback()
        _state.update { it.copy(busy = true, status = progress, isError = false) }
        viewModelScope.launch {
            val (message, isError) = withContext(rust) {
                try {
                    block() to false
                } catch (e: AudioException) {
                    Log.w(TAG, "Rust rejected the request", e)
                    describe(e) to true
                } catch (e: InvalidInput) {
                    e.message.orEmpty() to true
                } catch (e: Exception) {
                    Log.e(TAG, "Unexpected failure", e)
                    "Failed: ${e.message ?: e.javaClass.simpleName}" to true
                }
            }
            _state.update { it.copy(busy = false, status = message, isError = isError) }
        }
    }

    private fun requireTrack(): AudioTrack = track ?: throw InvalidInput("Choose a WAV file first")

    /** Pushes the form into Rust. Rust validates every value. */
    private fun applySettings(t: AudioTrack) {
        val s = _state.value
        t.setTrim(parseMs(s.trimStart, "Trim start"), parseMs(s.trimEnd, "Trim end"))
        t.setHighPass(
            if (s.highPassEnabled) HighPassSettings(parseFloat(s.cutoffHz, "Cutoff")) else null,
        )
        t.setNoiseGate(
            if (s.gateEnabled) NoiseGateSettings(parseFloat(s.thresholdDb, "Threshold")) else null,
        )
    }

    override fun onCleared() {
        player?.release()
        player = null
        // Close the native track on the serial Rust dispatcher. The close then
        // runs after any load or render still in flight (cancelling
        // viewModelScope doesn't stop blocking work already running), so a
        // track that a late load stores is closed too. viewModelScope is
        // already cancelled here, so a standalone scope is used.
        CoroutineScope(rust).launch {
            track?.close()
            track = null
        }
    }

    private class InvalidInput(message: String) : Exception(message)

    private companion object {
        fun parseMs(text: String, field: String): ULong {
            val seconds = text.trim().replace(',', '.').toDoubleOrNull()
            if (seconds == null || seconds < 0 || !seconds.isFinite()) {
                throw InvalidInput("$field: enter a number of seconds ≥ 0")
            }
            return Math.round(seconds * 1000).toULong()
        }

        fun parseFloat(text: String, field: String): Float =
            text.trim().replace(',', '.').toFloatOrNull()
                ?: throw InvalidInput("$field: enter a number")

        inline fun <T> timed(block: () -> T): Pair<T, Long> {
            val start = SystemClock.elapsedRealtime()
            val result = block()
            return result to SystemClock.elapsedRealtime() - start
        }

        fun clippedNote(info: RenderInfo) =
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
        }
    }
}

fun formatSeconds(ms: ULong): String = "%.3f".format(java.util.Locale.ROOT, ms.toLong() / 1000.0)
