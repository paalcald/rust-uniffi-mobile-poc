package org.example.audiopoc

import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import org.example.audiocore.Waveform
import kotlin.math.abs

/*
 * The screen's state machine, as types. Each state holds exactly the data
 * valid in it, so impossible combinations (playing with no preview, editing
 * with no track, two operations at once) can't be represented. Transitions
 * are pure functions here, unit-tested on the JVM; AudioViewModel only
 * performs side effects (Rust calls, files, MediaPlayer) and applies them.
 */

/** A range `[startMs, endMs)` on the source timeline. */
data class Span(val startMs: Long, val endMs: Long)

/**
 * The effects of one section. Settings are kept while an effect is off, so
 * switching it back on restores them; only enabled effects reach Rust.
 */
data class Effects(
    val highPass: Boolean = false,
    val cutoffHz: Float = 120f,
    val gate: Boolean = false,
    val thresholdDb: Float = -45f,
) {
    val any: Boolean get() = highPass || gate
}

/** A section with at least one effect, as Rust receives it. Null means the effect is off. */
data class Section(val span: Span, val cutoffHz: Float?, val thresholdDb: Float?)

/**
 * Everything a render depends on, and nothing else. Edits that leave it
 * unchanged (choosing a tool, selecting a section, adding a cut between two
 * sections without effects) keep the preview; any other edit makes it stale.
 */
data class RenderSpec(val clip: Span, val sections: List<Section>, val format: OutputFormat)

/** What the waveform does on a tap. */
enum class Tool { SELECT, CUT }

/** The two ends of the clip. */
enum class Handle { START, END }

/**
 * A finished preview render and the waveform of its output. [processed] is
 * null if reading the waveform back failed: the preview still plays, it
 * just isn't drawn over the source.
 */
data class Rendered(val info: RenderInfo, val elapsedMs: Long, val processed: Waveform?)

/** The preview file's relation to the current edit. */
sealed interface Preview {
    /** Nothing rendered for the current edit (never rendered, or edited since). */
    data object None : Preview

    /** The preview file matches the current edit and can be played. */
    data class Ready(val rendered: Rendered) : Preview

    data class Playing(val rendered: Rendered) : Preview
}

/** The rendered preview, ready or playing; null when stale. */
val Preview.rendered: Rendered?
    get() = when (this) {
        is Preview.Ready -> rendered
        is Preview.Playing -> rendered
        Preview.None -> null
    }

sealed interface Screen {
    data object NoTrack : Screen

    /**
     * A loaded track and its edit. Two independent things live on the
     * timeline: the **clip** (the kept range, what is rendered and
     * exported) and the **sections** that the cuts split the track into,
     * each with its own [Effects]. `effects` has one entry per section.
     */
    data class Editing(
        val fileName: String,
        val info: TrackInfo,
        val waveform: Waveform,
        /** The most sections Rust accepts (`maxEffectSections()`); the cut tool stops there. */
        val maxSections: Int,
        val clip: Span = Span(0, info.durationMs.toLong()),
        /** Sorted cut positions, strictly inside the track. */
        val cuts: List<Long> = emptyList(),
        val effects: List<Effects> = listOf(Effects()),
        /** Index of the selected section, whose effects the panel edits. */
        val selected: Int = 0,
        val format: OutputFormat = OutputFormat.MATCH_SOURCE,
        val tool: Tool = Tool.SELECT,
        val preview: Preview = Preview.None,
    ) : Screen {
        val durationMs: Long get() = info.durationMs.toLong()

        /** The sections between consecutive cuts, covering the whole track. */
        val sections: List<Span> get() = (listOf(0L) + cuts + durationMs).zipWithNext(::Span)

        val selectedSpan: Span get() = sections[selected]

        val selectedEffects: Effects get() = effects[selected]

        /** False once there are [maxSections] sections: Rust accepts no more. */
        val canCut: Boolean get() = sections.size < maxSections

        fun renderSpec(): RenderSpec = RenderSpec(
            clip = clip,
            sections = sections.zip(effects).filter { (_, e) -> e.any }.map { (span, e) ->
                Section(span, e.cutoffHz.takeIf { e.highPass }, e.thresholdDb.takeIf { e.gate })
            },
            format = format,
        )

        fun withTool(t: Tool): Editing = copy(tool = t)

        /** A tap on the waveform at [ms]; [toleranceMs] is a finger's width on the timeline. */
        fun tap(ms: Long, toleranceMs: Long): Editing = when (tool) {
            Tool.SELECT -> select(sectionAt(ms))
            Tool.CUT -> toggleCut(ms, toleranceMs)
        }

        /** The section containing [ms]; times past either end belong to the nearest section. */
        fun sectionAt(ms: Long): Int = sections.indexOfFirst { ms < it.endMs }.let { if (it < 0) sections.lastIndex else it }

        fun select(index: Int): Editing = copy(selected = index.coerceIn(sections.indices))

        /** Removes the cut nearest to [ms] if one is within [toleranceMs], or adds one there. */
        fun toggleCut(ms: Long, toleranceMs: Long): Editing {
            val nearest = cuts.indices.minByOrNull { abs(cuts[it] - ms) }
            return when {
                nearest != null && abs(cuts[nearest] - ms) <= toleranceMs -> removeCut(nearest)
                // Too close to an end of the track to leave a usable section.
                ms <= toleranceMs || ms >= durationMs - toleranceMs -> this
                !canCut -> this
                else -> addCut(ms)
            }
        }

        /** Splits the section containing [ms] in two; both halves keep its effects. */
        private fun addCut(ms: Long): Editing {
            val i = sectionAt(ms)
            return changed(
                copy(
                    cuts = (cuts + ms).sorted(),
                    effects = effects.take(i + 1) + effects[i] + effects.drop(i + 1),
                    selected = if (selected > i) selected + 1 else selected,
                ),
            )
        }

        /**
         * Merges the sections on both sides of cut [k]. The merged section
         * keeps the left one's effects, or the right one's if the left had
         * none, so removing a cut never silently drops an effect when one
         * side has none.
         */
        private fun removeCut(k: Int): Editing {
            val merged = effects[k].takeIf { it.any } ?: effects[k + 1]
            return changed(
                copy(
                    cuts = cuts.filterIndexed { i, _ -> i != k },
                    effects = effects.take(k) + merged + effects.drop(k + 2),
                    selected = if (selected > k) selected - 1 else selected,
                ),
            )
        }

        /** Removes every cut, merging all sections by the same rule as [removeCut]. */
        fun clearCuts(): Editing =
            changed(copy(cuts = emptyList(), effects = listOf(effects.firstOrNull { it.any } ?: Effects()), selected = 0))

        fun editEffects(change: (Effects) -> Effects): Editing =
            changed(copy(effects = effects.mapIndexed { i, e -> if (i == selected) change(e) else e }))

        /** Drags a clip handle to [ms], keeping the clip at least [MIN_CLIP_MS] long and inside the track. */
        fun moveHandle(handle: Handle, ms: Long): Editing = changed(
            copy(
                clip = when (handle) {
                    Handle.START -> clip.copy(startMs = ms.coerceIn(0, (clip.endMs - MIN_CLIP_MS).coerceAtLeast(0)))
                    Handle.END -> clip.copy(endMs = ms.coerceIn((clip.startMs + MIN_CLIP_MS).coerceAtMost(durationMs), durationMs))
                },
            ),
        )

        /** Keeps only the selected section: the clip becomes its range. */
        fun clipToSelection(): Editing = changed(copy(clip = selectedSpan))

        /** A clip typed exactly. Not checked here: Rust validates it when rendering. */
        fun withClip(span: Span): Editing = changed(copy(clip = span))

        fun withFormat(f: OutputFormat): Editing = changed(copy(format = f))

        /** [next], with the preview dropped if the edit changed what a render would produce. */
        private fun changed(next: Editing): Editing =
            if (next.renderSpec() == renderSpec()) next else next.copy(preview = Preview.None)

        fun previewRendered(r: Rendered): Editing = copy(preview = Preview.Ready(r))

        /** Only a ready preview can start playing. */
        fun play(): Editing = when (val p = preview) {
            is Preview.Ready -> copy(preview = Preview.Playing(p.rendered))
            else -> this
        }

        fun stop(): Editing = when (val p = preview) {
            is Preview.Playing -> copy(preview = Preview.Ready(p.rendered))
            else -> this
        }

        companion object {
            /** The shortest clip the handles allow. Rust needs at least one frame; 10 ms keeps both handles grabbable. */
            const val MIN_CLIP_MS = 10L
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

/** A one-off message for the user, shown once (as a snackbar) and then cleared. */
sealed interface Message {
    val text: String

    data class Info(override val text: String) : Message

    data class Error(override val text: String) : Message
}

data class UiState(
    val screen: Screen = Screen.NoTrack,
    val operation: Operation = Operation.Idle,
    val message: Message? = null,
) {
    val editing: Screen.Editing? get() = screen as? Screen.Editing

    /** Edits and actions are possible only with a track and nothing running. */
    val canEdit: Boolean get() = editing != null && operation == Operation.Idle

    /** Applies [change] to the editing state, if any. */
    fun mapEditing(change: (Screen.Editing) -> Screen.Editing): UiState =
        editing?.let { copy(screen = change(it)) } ?: this
}
