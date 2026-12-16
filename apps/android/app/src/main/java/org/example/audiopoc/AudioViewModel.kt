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

    private val rust = Dispatchers.IO.limitedParallelism(1)
    @Volatile private var track: AudioTrack? = null
    private var player: MediaPlayer? = null

    private val files = WorkFiles(app)
    private val previewFile get() = files.preview
    private val exportFile get() = files.export

    init {
        // A fresh ViewModel owns no track, preview or export, so files left
        // by a previous process (for example one killed mid-export) are stale.
        viewModelScope.launch(rust) {
            files.staged.delete()
            previewFile.delete()
            exportFile.delete()
        }
    }

    // ---- form edits (UI thread) ---------------------------------------------

    fun edit(change: (Form) -> Form) {
        stopPlayback()
        _state.update { s -> s.mapEditing { it.edit(change) } }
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
        Log.i(TAG, "Loaded $name: $info")
        track?.close()
        track = newTrack
        previewFile.delete()
        _state.update { it.copy(screen = Screen.Editing(name, info, Form.wholeTrack(info))) }
        Outcome(Status.Info("Loaded $name"))
    }

    fun renderPreview() = runOperation("Rendering preview…") {
        val (info, ms) = render(previewFile)
        Log.i(TAG, "Preview rendered in $ms ms: $info")
        _state.update { s -> s.mapEditing { it.previewRendered(info) } }
        Outcome(Status.Info("Preview ready · " + FormInput.renderSummary(info, ms)))
    }

    /**
     * Export, step 1: render and validate *before* asking for a destination,
     * so invalid settings never leave an empty document behind. On success
     * the state becomes [Operation.ExportReady] and the UI opens the save dialog.
     */
    fun startExport() = runOperation("Rendering export…") {
        val name = FormInput.exportName(_state.value.editing?.fileName)
        val (info, ms) = render(exportFile)
        Outcome(Status.Info("Rendered in $ms ms · choose where to save"), Operation.ExportReady(name, info))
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
        _state.update { it.copy(operation = Operation.Idle, status = Status.Error("Can't open the save dialog: $reason")) }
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
            _state.update { it.copy(status = Status.Error("Export was interrupted. Please export again.")) }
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
            Outcome(Status.Info("Exported " + FormInput.renderSummary(open.render, elapsedMs = null)))
        }
    }

    /** Export, step 3b: the user dismissed the save dialog. */
    fun cancelExport() {
        if (_state.value.operation !is Operation.ExportDialogOpen) return
        exportFile.delete()
        _state.update { it.copy(operation = Operation.Idle, status = Status.Info("Export cancelled")) }
    }

    fun togglePlayback() {
        val editing = _state.value.editing ?: return
        when (editing.preview) {
            is Preview.Playing -> stopPlayback()
            is Preview.Ready -> startPlayback()
            Preview.None -> Unit
        }
    }

    // ---- internals ------------------------------------------------------------

    /** The result of an operation: the status to show and the operation that follows. */
    private data class Outcome(val status: Status, val next: Operation = Operation.Idle)

    private fun startPlayback() {
        try {
            player = MediaPlayer().apply {
                setDataSource(previewFile.absolutePath)
                setOnCompletionListener {
                    stopPlayback()
                    _state.update { it.copy(status = Status.Info("Preview finished")) }
                }
                prepare()
                start()
            }
            _state.update { s -> s.mapEditing { it.play() }.copy(status = Status.Info("Playing preview")) }
        } catch (e: Exception) {
            Log.e(TAG, "Playback failed", e)
            stopPlayback()
            _state.update { it.copy(status = Status.Error("Playback failed: ${e.message}")) }
        }
    }

    private fun stopPlayback() {
        player?.release()
        player = null
        _state.update { s -> s.mapEditing { it.stop() } }
    }

    /** Pushes the form into Rust (which validates it) and renders to [file]. */
    private fun render(file: File): Pair<RenderInfo, Long> {
        val editing = _state.value.editing ?: throw FormInput.Invalid("Choose a WAV file first")
        val t = track ?: throw FormInput.Invalid("Choose a WAV file first")
        val f = editing.form
        t.setTrim(
            FormInput.parseSecondsToMs(f.trimStart, "Trim start"),
            FormInput.parseSecondsToMs(f.trimEnd, "Trim end"),
        )
        t.setHighPass(if (f.highPassEnabled) HighPassSettings(FormInput.parseNumber(f.cutoffHz, "Cutoff")) else null)
        t.setNoiseGate(if (f.gateEnabled) NoiseGateSettings(FormInput.parseNumber(f.thresholdDb, "Threshold")) else null)
        file.parentFile!!.mkdirs()
        val start = SystemClock.elapsedRealtime()
        val info = t.renderToFile(file.absolutePath, f.outputFormat)
        return info to SystemClock.elapsedRealtime() - start
    }

    /**
     * Moves [from] → [Operation.Running] → the [Outcome]'s next operation,
     * running [block] on the Rust dispatcher. Ignored unless the current
     * operation is [from], so operations never overlap. Any failure ends in
     * [Operation.Idle] with an error status.
     */
    private fun runOperation(label: String, from: Operation = Operation.Idle, block: suspend () -> Outcome) {
        if (_state.value.operation != from) return
        stopPlayback()
        _state.update { it.copy(operation = Operation.Running(label), status = Status.Info(label)) }
        viewModelScope.launch {
            val outcome = withContext(rust) {
                try {
                    block()
                } catch (e: AudioException) {
                    Log.w(TAG, "Rust rejected the request", e)
                    Outcome(Status.Error(FormInput.describe(e)))
                } catch (e: FormInput.Invalid) {
                    Outcome(Status.Error(e.message.orEmpty()))
                } catch (e: Exception) {
                    Log.e(TAG, "Unexpected failure", e)
                    Outcome(Status.Error("Failed: ${e.message ?: e.javaClass.simpleName}"))
                }
            }
            _state.update { it.copy(operation = outcome.next, status = outcome.status) }
        }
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
            exportFile.delete()
        }
    }
}
