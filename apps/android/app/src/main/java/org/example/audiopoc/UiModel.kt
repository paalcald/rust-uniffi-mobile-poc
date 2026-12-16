package org.example.audiopoc

import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo

/*
 * The screen's state machine, as types. Each state holds exactly the data
 * valid in it, so impossible combinations (playing with no preview, editing
 * with no track, two operations at once) can't be represented. Transitions
 * are pure functions here, unit-tested on the JVM; AudioViewModel only
 * performs side effects (Rust calls, files, MediaPlayer) and applies them.
 */

/** The edit form. Raw text as typed: it is parsed only when sent to Rust, which validates it. */
data class Form(
    val trimStart: String,
    val trimEnd: String,
    val highPassEnabled: Boolean = false,
    val cutoffHz: String = "100",
    val gateEnabled: Boolean = false,
    val thresholdDb: String = "-45",
    val outputFormat: OutputFormat = OutputFormat.MATCH_SOURCE,
) {
    companion object {
        /** A fresh form for a newly loaded track: the whole track, no filters. */
        fun wholeTrack(info: TrackInfo) = Form(trimStart = "0", trimEnd = FormInput.formatSeconds(info.durationMs))
    }
}

/** The preview file's relation to the current form. */
sealed interface Preview {
    /** Nothing rendered for the current form (never rendered, or the form changed since). */
    data object None : Preview

    /** The preview file matches the current form and can be played. */
    data class Ready(val info: RenderInfo) : Preview

    data class Playing(val info: RenderInfo) : Preview
}

sealed interface Screen {
    data object NoTrack : Screen

    data class Editing(
        val fileName: String,
        val info: TrackInfo,
        val form: Form,
        val preview: Preview = Preview.None,
    ) : Screen {
        /** Any form change makes the preview stale. */
        fun edit(change: (Form) -> Form): Editing = copy(form = change(form), preview = Preview.None)

        fun previewRendered(info: RenderInfo): Editing = copy(preview = Preview.Ready(info))

        /** Only a ready preview can start playing. */
        fun play(): Editing = when (val p = preview) {
            is Preview.Ready -> copy(preview = Preview.Playing(p.info))
            else -> this
        }

        fun stop(): Editing = when (val p = preview) {
            is Preview.Playing -> copy(preview = Preview.Ready(p.info))
            else -> this
        }
    }
}

/** What the app is doing. At most one operation runs at a time. */
sealed interface Operation {
    data object Idle : Operation

    /** A Rust call or file operation is running and can't be stopped (loading, saving). */
    data class Running(val label: String) : Operation

    /**
     * A render is running through the async API: it reports [progress]
     * (0..1) and can be cancelled, which stops the Rust work.
     */
    data class Rendering(val label: String, val progress: Float = 0f) : Operation {
        /** Progress only moves forward, and stays within 0..1. */
        fun advancedTo(fraction: Float): Rendering = copy(progress = fraction.coerceIn(progress, 1f))
    }

    /**
     * Export was rendered and validated, and the save dialog needs to open.
     * Rendering first means invalid settings are reported before any document
     * is created.
     */
    data class ExportReady(val suggestedName: String, val render: RenderInfo) : Operation

    /**
     * The save dialog is open. A separate state from [ExportReady], so a
     * recreated activity (for example after rotation) doesn't open a second
     * dialog. Only this state accepts the dialog's result.
     */
    data class ExportDialogOpen(val render: RenderInfo) : Operation
}

sealed interface Status {
    val text: String

    data class Info(override val text: String) : Status

    data class Error(override val text: String) : Status
}

data class UiState(
    val screen: Screen = Screen.NoTrack,
    val operation: Operation = Operation.Idle,
    val status: Status = Status.Info("Ready"),
) {
    val editing: Screen.Editing? get() = screen as? Screen.Editing

    /** Form controls and actions are usable only with a track and nothing running. */
    val canEdit: Boolean get() = editing != null && operation == Operation.Idle

    val canPlay: Boolean
        get() = operation == Operation.Idle && editing?.preview.let { it is Preview.Ready || it is Preview.Playing }

    /** Applies [change] to the editing state, if any. */
    fun mapEditing(change: (Screen.Editing) -> Screen.Editing): UiState =
        editing?.let { copy(screen = change(it)) } ?: this
}
