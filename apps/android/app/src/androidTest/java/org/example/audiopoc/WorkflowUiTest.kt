package org.example.audiopoc

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.TouchInjectionScope
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.click
import androidx.compose.ui.test.swipe
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onAllNodesWithTag
import androidx.compose.ui.test.onAllNodesWithText
import androidx.compose.ui.test.onNodeWithContentDescription
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
import androidx.compose.ui.test.performTouchInput
import androidx.compose.ui.unit.dp
import androidx.lifecycle.ViewModelProvider
import androidx.test.espresso.Espresso
import androidx.test.espresso.intent.Intents
import androidx.test.espresso.intent.Intents.intended
import androidx.test.espresso.intent.Intents.intending
import androidx.test.espresso.intent.VerificationModes.times
import androidx.test.espresso.intent.matcher.IntentMatchers.hasAction
import androidx.test.ext.junit.runners.AndroidJUnit4
import org.example.audiocore.OutputFormat
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Rule
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import kotlin.math.abs

/**
 * End-to-end UI tests of the demo workflow on a device: the real screen,
 * ViewModel, staging, native library and MediaPlayer. The waveform is driven
 * by touch, like a user would. Only the two system file pickers are stubbed
 * (Espresso-Intents), so no manual input is needed.
 */
@RunWith(AndroidJUnit4::class)
class WorkflowUiTest {
    @get:Rule val compose = createAndroidComposeRule<MainActivity>()

    private lateinit var dir: File
    private val work get() = WorkFiles(compose.activity)

    @Before fun setUp() {
        dir = File(compose.activity.noBackupFilesDir, "ui-test").apply { deleteRecursively(); mkdirs() }
        Intents.init()
    }

    @After fun tearDown() {
        Intents.release()
        dir.deleteRecursively()
    }

    // ---- helpers ----------------------------------------------------------

    private val trackMs = 4_000L

    private fun respondToPicker(action: String, file: File) {
        intending(hasAction(action)).respondWith(
            Instrumentation.ActivityResult(Activity.RESULT_OK, Intent().setData(Uri.fromFile(file))),
        )
    }

    private fun node(tag: String): SemanticsNodeInteraction = compose.onNodeWithTag(tag).performScrollTo()

    private fun waitFor(timeoutMs: Long = 15_000, condition: () -> Boolean) = compose.waitUntil(timeoutMs, condition)

    /** Waits for a snackbar (or any text) containing [text]. */
    private fun awaitMessage(text: String) = waitFor {
        compose.onAllNodesWithText(text, substring = true).fetchSemanticsNodes().isNotEmpty()
    }

    private fun status(): String =
        compose.onNodeWithTag(Tags.STATUS).fetchSemanticsNode().config[SemanticsProperties.Text].joinToString()

    private fun awaitStatus(prefix: String) = waitFor { status().startsWith(prefix) }

    /** The waveform's spoken state: clip, cuts, selected section, preview. */
    private fun waveform(): String =
        compose.onNodeWithTag(Tags.WAVEFORM).fetchSemanticsNode().config[SemanticsProperties.StateDescription]

    private fun loadFile(file: File) {
        respondToPicker(Intent.ACTION_OPEN_DOCUMENT, file)
        compose.onNodeWithTag(Tags.OPEN).performClick()
        waitFor { compose.onAllNodesWithTag(Tags.WAVEFORM).fetchSemanticsNodes().isNotEmpty() }
    }

    /** The x of [ms] on the waveform, matching WaveformEditor's 14 dp inset. */
    private fun TouchInjectionScope.x(ms: Long): Float {
        val inset = 14.dp.toPx()
        return inset + (width - 2 * inset) * ms / trackMs
    }

    private fun tapWaveform(ms: Long) = node(Tags.WAVEFORM).performTouchInput { click(Offset(x(ms), centerY)) }

    /** Drags a clip handle by its grip (below the waveform) from [fromMs] to [toMs]. */
    private fun dragHandle(fromMs: Long, toMs: Long) = node(Tags.WAVEFORM).performTouchInput {
        val y = height - 14.dp.toPx()
        swipe(Offset(x(fromMs), y), Offset(x(toMs), y), durationMillis = 400)
    }

    private fun cutAt(vararg ms: Long) {
        node(Tags.TOOL_CUT).performClick()
        ms.forEach(::tapWaveform)
        node(Tags.TOOL_SELECT).performClick()
    }

    /** Types the clip exactly, in seconds, through the clip dialog. */
    private fun typeClip(start: String, end: String) {
        node(Tags.CLIP).performClick()
        compose.onNodeWithTag(Tags.CLIP_START).performTextReplacement(start)
        compose.onNodeWithTag(Tags.CLIP_END).performTextReplacement(end)
        // An open keyboard can cover the next button, so a real tap would land on it.
        Espresso.closeSoftKeyboard()
        compose.waitForIdle()
        compose.onNodeWithTag(Tags.CLIP_APPLY).performClick()
    }

    private fun render() {
        compose.onNodeWithTag(Tags.RENDER).performClick()
        awaitStatus("Rendered by Rust")
    }

    /** The clip's start and end in ms, read from the waveform's state. */
    private fun clipMs(): Pair<Long, Long> {
        val m = Regex("""Clip (\d+):(\d+\.\d+) to (\d+):(\d+\.\d+)""").find(waveform())!!.groupValues
        fun ms(min: String, sec: String) = min.toLong() * 60_000 + Math.round(sec.toDouble() * 1000)
        return ms(m[1], m[2]) to ms(m[3], m[4])
    }

    /** 4 s, 48 kHz, 24-bit stereo: 1 s quiet hiss, 2 s 1 kHz tone, 1 s quiet hiss. */
    private fun recording(): File {
        val rate = 48_000
        val full = (1 shl 23).toDouble()
        val samples = IntArray(4 * rate * 2) { i ->
            val f = i / 2
            val t = f.toDouble() / rate
            val hiss = 0.003 * (((f * 7_919) % 1_000) / 500.0 - 1.0)
            val tone = if (t in 1.0..<3.0) 0.25 * kotlin.math.sin(2 * Math.PI * 1_000 * t) else 0.0
            ((hiss + tone) * full).toInt()
        }
        return File(dir, "recording.wav").also { TestWav.write(it, 2, rate, 24, samples) }
    }

    // ---- tests ------------------------------------------------------------

    @Test fun completeWorkflowFromPickToExport() {
        // 1. Pick a file: metadata and the waveform come back from Rust.
        loadFile(recording())
        compose.onNodeWithText("recording.wav").assertExists()
        // Rust decoded the file during load, so the staged copy is already gone.
        assertTrue(!work.staged.exists())
        for (chip in listOf("0:04.00", "48 kHz", "Stereo")) compose.onNodeWithText(chip).assertExists()
        node(Tags.format(OutputFormat.MATCH_SOURCE)).assertIsSelected()
        compose.onNodeWithText("Source · 24-bit").assertExists()

        // 2. Cut the track into hiss | tone | hiss with the scissors.
        cutAt(1_000, 3_000)
        assertTrue(waveform(), waveform().contains("Section 1 of 3"))

        // 3. Gate the first section only.
        tapWaveform(500)
        compose.onNodeWithText("Effects · section 1 of 3").assertExists()
        node(Tags.GATE).performClick()
        // ...and high-pass the tone.
        tapWaveform(2_000)
        compose.onNodeWithText("Effects · section 2 of 3").assertExists()
        node(Tags.HIGH_PASS).performClick()

        // 4. Clip exactly, then play: Play renders the stale preview first.
        typeClip("0.5", "3.5")
        assertEquals(500L to 3_500L, clipMs())
        assertEquals("Not rendered yet", status())
        compose.onNodeWithContentDescription("Play preview").performClick()
        // While playing, the playhead redraws every frame, so Compose never
        // goes idle and node queries would wait for playback to end. Watch
        // the ViewModel instead, and stop through it.
        val vm = ViewModelProvider(compose.activity)[AudioViewModel::class.java]
        waitFor { vm.state.value.editing?.preview is Preview.Playing }
        compose.runOnUiThread { vm.togglePlayback() }
        compose.onNodeWithContentDescription("Play preview").assertExists()
        assertTrue(status(), status().startsWith("Rendered by Rust in"))
        assertTrue(waveform(), waveform().endsWith("Processed preview shown."))

        // 5. Export through the (stubbed) save dialog.
        val exported = File(dir, "exported.wav")
        respondToPicker(Intent.ACTION_CREATE_DOCUMENT, exported)
        compose.onNodeWithTag(Tags.EXPORT).performClick()
        awaitMessage("Exported 3.000 s · 24-bit")

        // 6. The export is a valid 24-bit WAV and identical to the preview.
        val wav = TestWav.read(exported)
        assertEquals(listOf(2, 48_000, 24, 144_000), listOf(wav.channels, wav.sampleRate, wav.bits, wav.frames))
        assertArrayEquals(work.preview.readBytes(), exported.readBytes())
        // The gate is confined to its section: the hiss before the tone is
        // gone (export 0–0.45 s = source 0.5–0.95 s), the hiss after it is
        // untouched (export 2.6–3.0 s = source 3.1–3.5 s).
        val frames = { fromS: Double, toS: Double -> wav.samples.slice((2 * fromS * 48_000).toInt() until (2 * toS * 48_000).toInt()) }
        assertTrue("lead-in not gated", frames(0.0, 0.45).all { abs(it) < 64 })
        assertTrue("gate leaked past its section", frames(2.6, 3.0).any { abs(it) > 10_000 })
        assertTrue("tone missing", frames(1.0, 2.0).any { it > 1_000_000 })
        // The temporary export copy was cleaned up.
        assertTrue(!work.export.exists())
    }

    @Test fun handlesClipByTouchAndEditsMakeThePreviewStale() {
        loadFile(recording())
        dragHandle(0, 1_000)
        dragHandle(trackMs, 3_000)
        val (start, end) = clipMs()
        assertTrue("start $start", abs(start - 1_000) <= 40)
        assertTrue("end $end", abs(end - 3_000) <= 40)

        node(Tags.format(OutputFormat.PCM16)).performClick()
        render()
        val preview = TestWav.read(work.preview)
        assertEquals(16, preview.bits)
        // The labels round to 10 ms, so compare within that.
        assertTrue("${preview.frames} frames", abs(preview.frames - (end - start) * 48) <= 10 * 48)

        // Any edit that changes the render makes the preview stale.
        dragHandle(end, end - 500)
        awaitStatus("Not rendered yet")
        assertTrue(!waveform().contains("Processed preview shown"))
    }

    @Test fun cutsCanBeRemovedAndKeepOnlyThisClipsToASection() {
        loadFile(recording())
        cutAt(2_000)
        assertTrue(waveform(), waveform().contains("Section 1 of 2"))
        // Tapping a cut with the scissors removes it.
        cutAt(2_000)
        assertTrue(waveform(), waveform().contains("No cuts"))

        cutAt(1_000, 3_000)
        tapWaveform(2_000)
        node(Tags.KEEP_SECTION).performClick()
        val (start, end) = clipMs()
        assertTrue("$start–$end", abs(start - 1_000) <= 40 && abs(end - 3_000) <= 40)
        node(Tags.KEEP_SECTION).assertIsNotEnabled() // already the clip

        node(Tags.CLEAR_CUTS).performClick()
        assertTrue(waveform(), waveform().contains("No cuts"))
        compose.onNodeWithText("Effects · whole track").assertExists()
    }

    @Test fun invalidInputIsReportedNotCrashing() {
        loadFile(recording())

        // Not a number: the dialog says so and stays open.
        typeClip("abc", "4")
        compose.onNodeWithText("Start: enter a number of seconds ≥ 0").assertExists()
        // A number Rust rejects: reported from Rust when rendering.
        compose.onNodeWithTag(Tags.CLIP_START).performTextReplacement("0")
        compose.onNodeWithTag(Tags.CLIP_END).performTextReplacement("99")
        Espresso.closeSoftKeyboard()
        compose.waitForIdle()
        compose.onNodeWithTag(Tags.CLIP_APPLY).performClick()
        compose.onNodeWithTag(Tags.RENDER).performClick()
        awaitMessage("Invalid clip: end 99000 ms is past the track end (4000 ms)")
        assertEquals("Not rendered yet", status())
    }

    @Test fun exportWithInvalidSettingsNeverOpensTheSaveDialog() {
        loadFile(recording())
        typeClip("0", "99")
        compose.onNodeWithTag(Tags.EXPORT).performClick()
        awaitMessage("Invalid clip:")
        // Validation happens before any document is created.
        intended(hasAction(Intent.ACTION_CREATE_DOCUMENT), times(0))
        compose.onNodeWithTag(Tags.EXPORT).assertIsEnabled()
    }

    @Test fun cancellingTheSaveDialogDiscardsTheRender() {
        loadFile(recording())
        intending(hasAction(Intent.ACTION_CREATE_DOCUMENT))
            .respondWith(Instrumentation.ActivityResult(Activity.RESULT_CANCELED, null))
        compose.onNodeWithTag(Tags.EXPORT).performClick()
        awaitMessage("Export cancelled")
        intended(hasAction(Intent.ACTION_CREATE_DOCUMENT), times(1))
        assertTrue(!work.export.exists())
        compose.onNodeWithTag(Tags.RENDER).assertIsEnabled()
    }

    @Test fun saveDialogResultWithoutPendingExportIsReported() {
        // Simulates a picker result arriving after process death: a fresh
        // ViewModel, Idle, with no export pending.
        loadFile(recording())
        val stray = File(dir, "stray.wav").apply { writeText("") }
        compose.runOnUiThread {
            ViewModelProvider(compose.activity)[AudioViewModel::class.java].finishExport(Uri.fromFile(stray))
        }
        awaitMessage("Export was interrupted")
        compose.onNodeWithTag(Tags.EXPORT).assertIsEnabled()
    }

    @Test fun cancellingARenderStopsItAndRestoresTheControls() {
        loadFile(recording())
        // A playable preview exists first: a cancelled render must not leave it
        // (or a late-finishing render's file) looking current.
        render()
        assertTrue(waveform().endsWith("Processed preview shown."))
        compose.runOnUiThread {
            val vm = ViewModelProvider(compose.activity)[AudioViewModel::class.java]
            vm.renderPreview()
            vm.cancelOperation()
        }
        awaitMessage("Cancelled")
        assertTrue("a cancelled render left a preview", !work.preview.exists())
        assertEquals("Not rendered yet", status())
        assertTrue(!waveform().contains("Processed preview shown"))
        compose.onNodeWithTag(Tags.RENDER).assertIsEnabled()
        compose.onNodeWithTag(Tags.CANCEL).assertDoesNotExist()
    }

    @Test fun unsupportedFileShowsRustError() {
        val threeChannels = File(dir, "surround.wav").also { TestWav.write(it, 3, 48_000, 16, IntArray(300)) }
        respondToPicker(Intent.ACTION_OPEN_DOCUMENT, threeChannels)
        compose.onNodeWithTag(Tags.OPEN).performClick()
        awaitMessage("Unsupported channels: 3 channels")
        // Still on the empty screen: no editor, no transport.
        compose.onNodeWithTag(Tags.WAVEFORM).assertDoesNotExist()
        compose.onNodeWithTag(Tags.PLAY).assertDoesNotExist()
    }
}
