package org.example.audiopoc

import android.app.Activity
import android.app.Instrumentation
import android.content.Intent
import android.net.Uri
import androidx.compose.ui.semantics.SemanticsProperties
import androidx.compose.ui.test.SemanticsNodeInteraction
import androidx.compose.ui.test.assertIsEnabled
import androidx.compose.ui.test.assertIsNotEnabled
import androidx.compose.ui.test.assertIsSelected
import androidx.compose.ui.test.junit4.createAndroidComposeRule
import androidx.compose.ui.test.onNodeWithTag
import androidx.compose.ui.test.onNodeWithText
import androidx.compose.ui.test.performClick
import androidx.compose.ui.test.performScrollTo
import androidx.compose.ui.test.performTextReplacement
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

/**
 * End-to-end UI tests of the demo workflow on a device: the real screen,
 * ViewModel, staging, native library and MediaPlayer. Only the two system
 * file pickers are stubbed (Espresso-Intents), so no manual input is needed.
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

    private fun respondToPicker(action: String, file: File) {
        intending(hasAction(action)).respondWith(
            Instrumentation.ActivityResult(Activity.RESULT_OK, Intent().setData(Uri.fromFile(file))),
        )
    }

    private fun node(tag: String): SemanticsNodeInteraction = compose.onNodeWithTag(tag).performScrollTo()

    /**
     * Types into a field, then closes the soft keyboard the way a user would.
     * An open (or still-animating) keyboard can cover the next button, so a
     * real tap would land on the keyboard instead.
     */
    private fun type(tag: String, text: String) {
        node(tag).performTextReplacement(text)
        Espresso.closeSoftKeyboard()
        compose.waitForIdle()
    }
    private fun button(text: String): SemanticsNodeInteraction = compose.onNodeWithText(text).performScrollTo()

    private fun status(): String =
        compose.onNodeWithTag(Tags.STATUS).fetchSemanticsNode().config[SemanticsProperties.Text].joinToString()

    /** Waits for a status line starting with `prefix` (Rust runs off the UI thread). */
    private fun awaitStatus(prefix: String) {
        compose.waitUntil(timeoutMillis = 15_000) { status().startsWith("Status: $prefix") }
    }

    private fun loadFile(file: File) {
        respondToPicker(Intent.ACTION_OPEN_DOCUMENT, file)
        button("Choose WAV file").performClick()
        awaitStatus("Loaded")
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
        // 1. Pick a file: metadata comes back from Rust.
        loadFile(recording())
        compose.onNodeWithText("Track: recording.wav").assertExists()
        // Rust decoded the file during load, so the staged copy is already gone.
        assertTrue(!work.staged.exists())
        compose.onNodeWithText("Duration: 4.000 s (192000 frames)").assertExists()
        compose.onNodeWithText("Format: 48.0 kHz · Stereo · 24-bit").assertExists()
        compose.onNodeWithText("Match source (24-bit)").assertExists()
        node(Tags.format(OutputFormat.MATCH_SOURCE)).assertIsSelected()

        // 2. Configure trim and both filters.
        type(Tags.TRIM_START, "0.5")
        type(Tags.TRIM_END, "3.5")
        node(Tags.HIGH_PASS).performClick()
        type(Tags.CUTOFF, "120")
        node(Tags.GATE).performClick()
        type(Tags.THRESHOLD, "-40")

        // 3. Render a preview.
        button("Play preview").assertIsNotEnabled()
        button("Render preview").performClick()
        awaitStatus("Preview ready")
        assertTrue(status(), status().contains("3.000 s · 24-bit"))

        // 4. Play it with the platform player, then stop.
        button("Play preview").assertIsEnabled().performClick()
        compose.waitUntil(5_000) { status() == "Status: Playing preview" }
        button("Stop preview").performClick()
        button("Play preview").assertExists()

        // 5. Export through the (stubbed) save dialog.
        val exported = File(dir, "exported.wav")
        respondToPicker(Intent.ACTION_CREATE_DOCUMENT, exported)
        button("Export WAV").performClick()
        awaitStatus("Exported")

        // 6. The export is a valid 24-bit WAV and identical to the preview.
        val wav = TestWav.read(exported)
        assertEquals(listOf(2, 48_000, 24, 144_000), listOf(wav.channels, wav.sampleRate, wav.bits, wav.frames))
        val preview = work.preview
        assertArrayEquals(preview.readBytes(), exported.readBytes())
        // The gate removed the hiss before the tone; the tone survives.
        val leadIn = wav.samples.take(2 * 24_000) // first 0.5 s
        assertTrue("lead-in not gated", leadIn.all { kotlin.math.abs(it) < 64 })
        assertTrue("tone missing", wav.samples.drop(2 * 48_000).take(2 * 48_000).any { it > 1_000_000 })
        // The temporary export copy was cleaned up.
        assertTrue(!work.export.exists())
    }

    @Test fun editingInvalidatesPreviewAndFormatChoiceIsHonoured() {
        loadFile(recording())
        node(Tags.format(OutputFormat.PCM16)).performClick()
        button("Render preview").performClick()
        awaitStatus("Preview ready")
        assertTrue(status(), status().contains("16-bit"))
        assertEquals(16, TestWav.read(work.preview).bits)

        // Any edit makes the preview stale.
        type(Tags.TRIM_END, "2")
        button("Play preview").assertIsNotEnabled()
    }

    @Test fun invalidInputIsReportedNotCrashing() {
        loadFile(recording())

        type(Tags.TRIM_START, "abc")
        button("Render preview").performClick()
        awaitStatus("Trim start: enter")

        type(Tags.TRIM_START, "0")
        type(Tags.TRIM_END, "99")
        button("Render preview").performClick()
        awaitStatus("Invalid trim: end 99000 ms is past the track end (4000 ms)")

        type(Tags.TRIM_END, "4")
        node(Tags.HIGH_PASS).performClick()
        type(Tags.CUTOFF, "5")
        button("Render preview").performClick()
        awaitStatus("Invalid filter:")
    }

    @Test fun exportWithInvalidSettingsNeverOpensTheSaveDialog() {
        loadFile(recording())
        type(Tags.TRIM_END, "99")
        button("Export WAV").performClick()
        awaitStatus("Invalid trim:")
        // Validation happens before any document is created.
        intended(hasAction(Intent.ACTION_CREATE_DOCUMENT), times(0))
        button("Export WAV").assertIsEnabled()
    }

    @Test fun cancellingTheSaveDialogDiscardsTheRender() {
        loadFile(recording())
        intending(hasAction(Intent.ACTION_CREATE_DOCUMENT))
            .respondWith(Instrumentation.ActivityResult(Activity.RESULT_CANCELED, null))
        button("Export WAV").performClick()
        awaitStatus("Export cancelled")
        intended(hasAction(Intent.ACTION_CREATE_DOCUMENT), times(1))
        assertTrue(!work.export.exists())
        button("Render preview").assertIsEnabled()
    }

    @Test fun saveDialogResultWithoutPendingExportIsReported() {
        // Simulates a picker result arriving after process death: a fresh
        // ViewModel, Idle, with no export pending.
        loadFile(recording())
        val stray = File(dir, "stray.wav").apply { writeText("") }
        compose.runOnUiThread {
            ViewModelProvider(compose.activity)[AudioViewModel::class.java].finishExport(Uri.fromFile(stray))
        }
        awaitStatus("Export was interrupted")
        button("Export WAV").assertIsEnabled()
    }

    @Test fun cancellingARenderStopsItAndRestoresTheControls() {
        loadFile(recording())
        // A playable preview exists first: a cancelled render must not leave it
        // (or a late-finishing render's file) looking current.
        button("Render preview").performClick()
        awaitStatus("Preview ready")
        button("Play preview").assertIsEnabled()
        compose.runOnUiThread {
            val vm = ViewModelProvider(compose.activity)[AudioViewModel::class.java]
            vm.renderPreview()
            vm.cancelOperation()
        }
        awaitStatus("Cancelled")
        assertTrue("a cancelled render left a preview", !work.preview.exists())
        button("Render preview").assertIsEnabled()
        button("Play preview").assertIsNotEnabled()
    }

    @Test fun unsupportedFileShowsRustError() {
        val threeChannels = File(dir, "surround.wav").also { TestWav.write(it, 3, 48_000, 16, IntArray(300)) }
        respondToPicker(Intent.ACTION_OPEN_DOCUMENT, threeChannels)
        button("Choose WAV file").performClick()
        awaitStatus("Unsupported channels: 3 channels")
        button("Render preview").assertIsNotEnabled()
    }
}
