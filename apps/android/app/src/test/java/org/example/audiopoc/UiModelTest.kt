package org.example.audiopoc

import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import org.example.audiocore.Waveform
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** JVM unit tests for the screen state machine's pure transitions. */
class UiModelTest {
    private val info = TrackInfo(4_000uL, 48_000u, 2u, 192_000uL, 24u, false)
    private val render = RenderInfo("/p", 4_000uL, 48_000u, 2u, 192_000uL, 24u, 0uL)
    private val rendered = Rendered(render, 5, Waveform(listOf(-0.5f), listOf(0.5f)))
    private val editing = Screen.Editing("a.wav", info, Waveform(emptyList(), emptyList()))

    private val gate = Effects(gate = true, thresholdDb = -40f)

    /** Cuts at [ms], in the Cut tool. */
    private fun Screen.Editing.cutAt(vararg ms: Long) = ms.fold(withTool(Tool.CUT)) { e, t -> e.tap(t, 20) }

    @Test fun aNewTrackIsOneSectionClippedToTheWholeTrack() {
        assertEquals(Span(0, 4_000), editing.clip)
        assertEquals(listOf(Span(0, 4_000)), editing.sections)
        assertEquals(RenderSpec(Span(0, 4_000), emptyList(), OutputFormat.MATCH_SOURCE), editing.renderSpec())
    }

    @Test fun cutsSplitTheTrackIntoSections() {
        val cut = editing.cutAt(3_000, 1_000)
        assertEquals(listOf(1_000L, 3_000L), cut.cuts)
        assertEquals(listOf(Span(0, 1_000), Span(1_000, 3_000), Span(3_000, 4_000)), cut.sections)
        assertEquals(3, cut.effects.size)
    }

    @Test fun tappingNearACutRemovesItAndNearTheEndsDoesNothing() {
        val cut = editing.cutAt(1_000)
        assertEquals(emptyList<Long>(), cut.tap(1_015, 20).cuts)
        assertSame(cut, cut.tap(10, 20))
        assertSame(cut, cut.tap(3_990, 20))
    }

    @Test fun cuttingStopsAtTheSectionLimitThatRustAccepts() {
        val full = editing.cutAt(*LongArray(Screen.Editing.MAX_SECTIONS - 1) { 50L * (it + 1) })
        assertEquals(Screen.Editing.MAX_SECTIONS, full.sections.size)
        assertFalse(full.canCut)
        assertSame(full, full.tap(3_500, 20))
        // Removing a cut is still allowed, and makes room again.
        val less = full.tap(50, 20)
        assertTrue(less.canCut)
        assertEquals(Screen.Editing.MAX_SECTIONS - 1, less.sections.size)
    }

    @Test fun selectToolSelectsTheTappedSection() {
        val cut = editing.cutAt(1_000, 3_000).withTool(Tool.SELECT)
        assertEquals(1, cut.tap(2_000, 20).selected)
        assertEquals(Span(1_000, 3_000), cut.tap(2_000, 20).selectedSpan)
        assertEquals(2, cut.tap(4_000, 20).selected) // the track end belongs to the last section
        assertEquals(listOf(1_000L, 3_000L), cut.tap(2_000, 20).cuts) // selecting never cuts
    }

    @Test fun effectsApplyToTheSelectedSectionOnly() {
        val e = editing.cutAt(1_000, 3_000).select(1).editEffects { gate }
        assertEquals(listOf(Effects(), gate, Effects()), e.effects)
        assertEquals(listOf(Section(Span(1_000, 3_000), null, -40f)), e.renderSpec().sections)
    }

    @Test fun disabledEffectsDoNotReachRust() {
        val e = editing.editEffects { it.copy(cutoffHz = 300f) }
        assertEquals(emptyList<Section>(), e.renderSpec().sections)
        val hp = e.editEffects { it.copy(highPass = true) }
        assertEquals(listOf(Section(Span(0, 4_000), 300f, null)), hp.renderSpec().sections)
    }

    @Test fun cuttingASectionGivesBothHalvesItsEffects() {
        val e = editing.editEffects { gate }.cutAt(2_000)
        assertEquals(listOf(gate, gate), e.effects)
        assertEquals(
            listOf(Section(Span(0, 2_000), null, -40f), Section(Span(2_000, 4_000), null, -40f)),
            e.renderSpec().sections,
        )
    }

    @Test fun removingACutKeepsTheEffectsOfWhicheverSideHadThem() {
        val right = editing.cutAt(2_000).select(1).editEffects { gate }
        assertEquals(listOf(gate), right.withTool(Tool.CUT).tap(2_000, 20).effects)
        val hp = Effects(highPass = true)
        val both = editing.cutAt(2_000).editEffects { hp }.select(1).editEffects { gate }
        assertEquals(listOf(hp), both.withTool(Tool.CUT).tap(2_000, 20).effects)
        assertEquals(listOf(hp), both.clearCuts().effects)
    }

    @Test fun selectionFollowsItsSectionWhenCutsChange() {
        val e = editing.cutAt(2_000).select(1) // 2000–4000
        val split = e.tap(1_000, 20) // a cut before it shifts its index
        assertEquals(Span(2_000, 4_000), split.selectedSpan)
        assertEquals(Span(2_000, 4_000), split.tap(1_000, 20).selectedSpan)
        assertEquals(0, e.clearCuts().selected)
    }

    @Test fun handlesMoveTheClipButNeverCrossOrLeaveTheTrack() {
        val e = editing.moveHandle(Handle.START, 500).moveHandle(Handle.END, 3_500)
        assertEquals(Span(500, 3_500), e.clip)
        assertEquals(Span(3_490, 3_500), e.moveHandle(Handle.START, 3_900).clip)
        assertEquals(Span(500, 510), e.moveHandle(Handle.END, 0).clip)
        assertEquals(Span(0, 4_000), e.moveHandle(Handle.START, -50).moveHandle(Handle.END, 9_000).clip)
    }

    @Test fun keepOnlyThisClipsToTheSelectedSection() {
        val e = editing.cutAt(1_000, 3_000).select(1).clipToSelection()
        assertEquals(Span(1_000, 3_000), e.clip)
    }

    @Test fun previewLifecycle() {
        val ready = editing.previewRendered(rendered)
        assertEquals(Preview.Ready(rendered), ready.preview)
        val playing = ready.play()
        assertEquals(Preview.Playing(rendered), playing.preview)
        assertEquals(rendered, playing.preview.rendered)
        assertEquals(Preview.Ready(rendered), playing.stop().preview)
    }

    @Test fun cannotPlayWithoutAReadyPreview() {
        assertSame(editing, editing.play())
        assertSame(editing, editing.stop())
        assertNull(editing.preview.rendered)
    }

    @Test fun editsThatChangeTheRenderMakeThePreviewStale() {
        val ready = editing.previewRendered(rendered)
        val stale = listOf<(Screen.Editing) -> Screen.Editing>(
            { it.moveHandle(Handle.START, 100) },
            { it.editEffects { gate } },
            { it.withFormat(OutputFormat.PCM16) },
            { it.withClip(Span(0, 99_000)) },
        )
        for (edit in stale) {
            assertEquals(Preview.None, edit(ready).preview)
            assertEquals(Preview.None, edit(ready.play()).preview)
        }
    }

    @Test fun editsThatLeaveTheRenderAloneKeepThePreview() {
        val ready = editing.previewRendered(rendered)
        val kept = listOf<(Screen.Editing) -> Screen.Editing>(
            { it.withTool(Tool.CUT) },
            { it.cutAt(2_000) }, // no effects on either side: same render
            { it.cutAt(2_000).select(1) },
            { it.editEffects { e -> e.copy(cutoffHz = 500f) } }, // high-pass is off
        )
        for (edit in kept) assertEquals(Preview.Ready(rendered), edit(ready).preview)
        // But a cut through a section with effects moves a section edge.
        assertEquals(Preview.None, ready.editEffects { gate }.previewRendered(rendered).cutAt(2_000).preview)
    }

    @Test fun controlsFollowTheOperation() {
        assertFalse("no track", UiState().canEdit)
        val idle = UiState(screen = editing)
        assertTrue(idle.canEdit)
        assertFalse(idle.copy(operation = Operation.Running("x")).canEdit)
        assertFalse(idle.copy(operation = Operation.ExportDialogOpen(render)).canEdit)
    }

    @Test fun renderProgressOnlyMovesForwardWithinZeroToOne() {
        val r = Operation.Rendering("Rendering preview…")
        assertEquals(0.5f, r.advancedTo(0.5f).progress)
        assertEquals(0.5f, r.advancedTo(0.5f).advancedTo(0.2f).progress)
        assertEquals(1f, r.advancedTo(1.7f).progress)
    }

    @Test fun aRunningRenderBlocksEditing() {
        val rendering = UiState(screen = editing.previewRendered(rendered), operation = Operation.Rendering("x"))
        assertFalse(rendering.canEdit)
    }

    @Test fun mapEditingIsANoOpWithoutATrack() {
        val empty = UiState()
        assertSame(empty, empty.mapEditing { it.play() })
    }
}
