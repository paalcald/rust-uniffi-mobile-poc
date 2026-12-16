package org.example.audiopoc

import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.TrackInfo
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test

/** JVM unit tests for the screen state machine's pure transitions. */
class UiModelTest {
    private val info = TrackInfo(3_250uL, 48_000u, 2u, 156_000uL, 24u, false)
    private val render = RenderInfo("/p", 3_000uL, 48_000u, 2u, 144_000uL, 24u, 0uL)
    private val editing = Screen.Editing("a.wav", info, Form.wholeTrack(info))

    @Test fun newTrackFormCoversWholeTrackWithNoFilters() {
        val f = Form.wholeTrack(info)
        assertEquals("0", f.trimStart)
        assertEquals("3.250", f.trimEnd)
        assertFalse(f.highPassEnabled || f.gateEnabled)
        assertEquals(OutputFormat.MATCH_SOURCE, f.outputFormat)
    }

    @Test fun previewLifecycle() {
        val ready = editing.previewRendered(render)
        assertEquals(Preview.Ready(render), ready.preview)
        val playing = ready.play()
        assertEquals(Preview.Playing(render), playing.preview)
        assertEquals(Preview.Ready(render), playing.stop().preview)
    }

    @Test fun cannotPlayWithoutAReadyPreview() {
        assertSame(editing, editing.play())
        assertSame(editing, editing.stop())
    }

    @Test fun anyEditMakesThePreviewStale() {
        for (playingOrReady in listOf(editing.previewRendered(render), editing.previewRendered(render).play())) {
            val edited = playingOrReady.edit { it.copy(trimEnd = "2") }
            assertEquals(Preview.None, edited.preview)
            assertEquals("2", edited.form.trimEnd)
        }
    }

    @Test fun controlsFollowTheOperation() {
        assertFalse("no track", UiState().canEdit)
        val idle = UiState(screen = editing)
        assertTrue(idle.canEdit)
        assertFalse(idle.copy(operation = Operation.Running("x")).canEdit)
        assertFalse(idle.copy(operation = Operation.ExportDialogOpen(render)).canEdit)
    }

    @Test fun playButtonNeedsAPreviewAndNoOperation() {
        assertFalse(UiState(screen = editing).canPlay)
        val ready = UiState(screen = editing.previewRendered(render))
        assertTrue(ready.canPlay)
        assertTrue(ready.mapEditing { it.play() }.canPlay) // the Stop button
        assertFalse(ready.copy(operation = Operation.Running("x")).canPlay)
    }

    @Test fun renderProgressOnlyMovesForwardWithinZeroToOne() {
        val r = Operation.Rendering("Rendering preview…")
        assertEquals(0.5f, r.advancedTo(0.5f).progress)
        assertEquals(0.5f, r.advancedTo(0.5f).advancedTo(0.2f).progress)
        assertEquals(1f, r.advancedTo(1.7f).progress)
    }

    @Test fun aRunningRenderBlocksEditingAndPlayback() {
        val rendering = UiState(screen = editing.previewRendered(render), operation = Operation.Rendering("x"))
        assertFalse(rendering.canEdit)
        assertFalse(rendering.canPlay)
    }

    @Test fun mapEditingIsANoOpWithoutATrack() {
        val empty = UiState()
        assertSame(empty, empty.mapEditing { it.play() })
    }
}
