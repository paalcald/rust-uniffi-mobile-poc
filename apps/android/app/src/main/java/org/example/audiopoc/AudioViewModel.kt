package org.example.audiopoc

import android.app.Application
import android.media.MediaPlayer
import android.net.Uri
import android.os.SystemClock
import android.provider.DocumentsContract
import android.util.Log
import androidx.lifecycle.AndroidViewModel
import androidx.lifecycle.viewModelScope
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.flow.update
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.example.audiocore.AudioException
import org.example.audiocore.maxEffectSections
import org.example.audiocore.AudioTrack
import org.example.audiocore.EffectSection
import org.example.audiocore.HighPassSettings
import org.example.audiocore.NoiseGateSettings
import org.example.audiocore.RenderInfo
import java.io.File

private const val TAG = "AudioPoC"

/**
 * Performs the side effects of the state machine in UiModel.kt: Rust calls,
 * files and MediaPlayer. The state transitions themselves are the pure
 * functions there.
 *
 * All Rust calls run on [rust], a single-threaded view of the IO dispatcher,
 * so they never block the UI thread and never overlap. That is the "one
 * operation at a time per track" contract, and [Operation] reflects it in
 * the UI.
 */
class AudioViewModel(app: Application) : AndroidViewModel(app) {
    private val _state = MutableStateFlow(UiState())
    val state: StateFlow<UiState> = _state.asStateFlow()

    private val _playheadMs = MutableStateFlow<Long?>(null)

    /** Position in the playing preview, in ms from its start; null when not playing. */
    val playheadMs: StateFlow<Long?> = _playheadMs.asStateFlow()

    private val rust = Dispatchers.IO.limitedParallelism(1)
    @Volatile private var track: AudioTrack? = null
    private var player: MediaPlayer? = null
    private var playheadJob: Job? = null

    private val files = WorkFiles(app)
    private val previewFile get() = files.preview
    private val exportFile get() = files.export

    /**
     * Waveform resolution: one bucket per pixel of the widest the waveform
     * can be drawn (the display's longer side, for landscape). Asked once at
     * load, so drawing never calls into Rust.
     */
    private val waveformBuckets: Int =
        app.resources.displayMetrics.let { maxOf(it.widthPixels, it.heightPixels) }

    init {
        // A fresh ViewModel owns no track, preview or export, so files left
        // by a previous process (for example one killed mid-export) are stale.
        viewModelScope.launch(rust) {
            files.staged.delete()
            previewFile.delete()
            exportFile.delete()
        }
    }

    // ---- edits (UI thread) --------------------------------------------------

    /** Applies an edit. Ignored while an operation runs; an edit that makes the preview stale also stops it playing. */
    fun update(change: (Screen.Editing) -> Screen.Editing) {
        _state.update { s -> if (s.canEdit) s.mapEditing(change) else s }
        if (_state.value.editing?.preview !is Preview.Playing) releasePlayer()
    }

    /** The UI showed [shown]; clear it unless a newer message replaced it. */
    fun messageShown(shown: Message) {
        _state.update { if (it.message === shown) it.copy(message = null) else it }
    }

    // ---- operations ---------------------------------------------------------

    fun load(uri: Uri) = runOperation("Loading…") {
        val ctx = getApplication<Application>()
        val name = runCatching { Staging.displayName(ctx, uri) }.getOrDefault("selected file")
        // Rust decodes the whole file into memory during load, so the staged
        // copy is only needed for the duration of this call.
        val staged = Staging.stage(ctx, uri, files.staged)
        val newTrack = try {
            AudioTrack.load(staged.absolutePath)
        } finally {
            staged.delete()
        }
        val info = newTrack.info()
        val waveform = newTrack.waveform(waveformBuckets.toUInt())
        Log.i(TAG, "Loaded $name: $info")
        track?.close()
        track = newTrack
        previewFile.delete()
        Outcome(apply = { it.copy(screen = Screen.Editing(name, info, waveform, maxEffectSections().toInt())) })
    }

    fun renderPreview() = runOperation("Rendering preview…") { renderPreviewOutcome(playAfter = false) }

    /** Play/Stop. A stale preview is rendered first, then played. */
    fun togglePlayback() {
        val editing = _state.value.editing ?: return
        when (editing.preview) {
            is Preview.Playing -> stopPlayback()
            is Preview.Ready -> startPlayback()
            Preview.None -> runOperation("Rendering preview…") { renderPreviewOutcome(playAfter = true) }
        }
    }

    /**
     * Export, step 1: render and validate *before* asking for a destination,
     * so invalid settings never leave an empty document behind. On success
     * the state becomes [Operation.ExportReady] and the UI opens the save dialog.
     */
    fun startExport() = runOperation("Rendering export…") {
        val name = FormInput.exportName(_state.value.editing?.fileName)
        val (info, _) = render(exportFile)
        Outcome(next = Operation.ExportReady(name, info))
    }

    /** Export, step 2: the UI has opened the save dialog. */
    fun exportDialogOpened() {
        _state.update { s ->
            val ready = s.operation as? Operation.ExportReady ?: return@update s
            s.copy(operation = Operation.ExportDialogOpen(ready.render))
        }
    }

    /** Export, step 2 failed: the save dialog couldn't be shown (e.g. no document provider). */
    fun exportDialogFailed(reason: String) {
        if (_state.value.operation !is Operation.ExportReady) return
        exportFile.delete()
        _state.update { it.copy(operation = Operation.Idle, message = Message.Error("Can't open the save dialog: $reason")) }
    }

    /** Export, step 3a: the user chose a destination. */
    fun finishExport(destination: Uri) {
        val open = _state.value.operation as? Operation.ExportDialogOpen
        if (open == null) {
            // No export is pending here, e.g. the process was killed while the
            // dialog was open, and this is a new ViewModel. The picker already
            // created the document, so remove it rather than leave it empty.
            val ctx = getApplication<Application>()
            runCatching { DocumentsContract.deleteDocument(ctx.contentResolver, destination) }
            _state.update { it.copy(message = Message.Error("Export was interrupted. Please export again.")) }
            return
        }
        runOperation("Saving…", from = open) {
            val ctx = getApplication<Application>()
            try {
                Staging.copyToUri(ctx, exportFile, destination)
            } catch (e: Exception) {
                // The picker already created the document: don't leave it empty.
                runCatching { DocumentsContract.deleteDocument(ctx.contentResolver, destination) }
                throw e
            } finally {
                exportFile.delete()
            }
            Outcome(Message.Info("Exported " + FormInput.renderSummary(open.render)))
        }
    }

    /** Export, step 3b: the user dismissed the save dialog. */
    fun cancelExport() {
        if (_state.value.operation !is Operation.ExportDialogOpen) return
        exportFile.delete()
        _state.update { it.copy(operation = Operation.Idle, message = Message.Info("Export cancelled")) }
    }

    // ---- internals ------------------------------------------------------------

    /**
     * The result of an operation: the message to show, the operation that
     * follows, its change to the screen (applied with them in one update),
     * and an action to run on the UI thread once that update is in.
     */
    private data class Outcome(
        val message: Message? = null,
        val next: Operation = Operation.Idle,
        val apply: (UiState) -> UiState = { it },
        val then: (() -> Unit)? = null,
    )

    /**
     * Renders the preview, then reads its waveform back through Rust (the
     * preview is a WAV like any other), so the UI can draw what the effects
     * did. Only the clip is rendered, so the bucket count is scaled to keep
     * the same resolution as the source waveform.
     */
    private fun renderPreviewOutcome(playAfter: Boolean): Outcome {
        val editing = _state.value.editing ?: throw FormInput.Invalid("Choose a WAV file first")
        val (info, ms) = render(previewFile)
        Log.i(TAG, "Preview rendered in $ms ms: $info")
        val buckets = (waveformBuckets.toLong() * info.durationMs.toLong() / editing.durationMs.coerceAtLeast(1))
            .coerceIn(1, Int.MAX_VALUE.toLong())
        // The render succeeded; failing to read it back only loses the overlay.
        val processed = try {
            AudioTrack.load(previewFile.absolutePath).use { it.waveform(buckets.toUInt()) }
        } catch (e: AudioException) {
            Log.w(TAG, "Preview waveform unavailable", e)
            null
        }
        return Outcome(
            apply = { s -> s.mapEditing { it.previewRendered(Rendered(info, ms, processed)) } },
            then = if (playAfter) ::startPlayback else null,
        )
    }

    private fun startPlayback() {
        if (_state.value.editing?.preview !is Preview.Ready) return
        try {
            val p = MediaPlayer().apply {
                setDataSource(previewFile.absolutePath)
                setOnCompletionListener { stopPlayback() }
                prepare()
                start()
            }
            player = p
            _state.update { s -> s.mapEditing { it.play() } }
            playheadJob = viewModelScope.launch {
                while (isActive) {
                    _playheadMs.value = p.currentPosition.toLong()
                    delay(16) // about one frame
                }
            }
        } catch (e: Exception) {
            Log.e(TAG, "Playback failed", e)
            stopPlayback()
            _state.update { it.copy(message = Message.Error("Playback failed: ${e.message}")) }
        }
    }

    private fun stopPlayback() {
        releasePlayer()
        _state.update { s -> s.mapEditing { it.stop() } }
    }

    private fun releasePlayer() {
        playheadJob?.cancel()
        playheadJob = null
        _playheadMs.value = null
        player?.release()
        player = null
    }

    /** Pushes the edit into Rust (which validates it) and renders to [file]. */
    private fun render(file: File): Pair<RenderInfo, Long> {
        val editing = _state.value.editing ?: throw FormInput.Invalid("Choose a WAV file first")
        val t = track ?: throw FormInput.Invalid("Choose a WAV file first")
        val spec = editing.renderSpec()
        t.setTrim(spec.clip.startMs.toULong(), spec.clip.endMs.toULong())
        t.setEffectSections(
            spec.sections.map { s ->
                EffectSection(
                    startMs = s.span.startMs.toULong(),
                    endMs = s.span.endMs.toULong(),
                    highPass = s.cutoffHz?.let(::HighPassSettings),
                    noiseGate = s.thresholdDb?.let(::NoiseGateSettings),
                )
            },
        )
        file.parentFile!!.mkdirs()
        val start = SystemClock.elapsedRealtime()
        val info = t.renderToFile(file.absolutePath, spec.format)
        return info to SystemClock.elapsedRealtime() - start
    }

    /**
     * Moves [from] → [Operation.Running] → the [Outcome]'s next operation,
     * running [block] on the Rust dispatcher. Ignored unless the current
     * operation is [from], so operations never overlap. Any failure ends in
     * [Operation.Idle] with an error message.
     */
    private fun runOperation(label: String, from: Operation = Operation.Idle, block: suspend () -> Outcome) {
        if (_state.value.operation != from) return
        stopPlayback()
        _state.update { it.copy(operation = Operation.Running(label)) }
        viewModelScope.launch {
            val outcome = withContext(rust) {
                try {
                    block()
                } catch (e: AudioException) {
                    Log.w(TAG, "Rust rejected the request", e)
                    Outcome(Message.Error(FormInput.describe(e)))
                } catch (e: FormInput.Invalid) {
                    Outcome(Message.Error(e.message.orEmpty()))
                } catch (e: Exception) {
                    Log.e(TAG, "Unexpected failure", e)
                    Outcome(Message.Error("Failed: ${e.message ?: e.javaClass.simpleName}"))
                }
            }
            _state.update { s ->
                outcome.apply(s).copy(operation = outcome.next, message = outcome.message ?: s.message)
            }
            outcome.then?.invoke()
        }
    }

    override fun onCleared() {
        releasePlayer()
        // Close the native track on the serial Rust dispatcher. The close then
        // runs after any load or render still in flight (cancelling
        // viewModelScope doesn't stop blocking work already running), so a
        // track that a late load stores is closed too. viewModelScope is
        // already cancelled here, so a standalone scope is used.
        CoroutineScope(rust).launch {
            track?.close()
            track = null
            exportFile.delete()
        }
    }
}
