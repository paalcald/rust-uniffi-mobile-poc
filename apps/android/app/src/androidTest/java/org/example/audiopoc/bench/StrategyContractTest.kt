package org.example.audiopoc.bench

import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.example.audiocore.AudioException
import org.example.audiocore.EffectSection
import org.example.audiocore.HighPassSettings
import org.example.audiocore.NoiseGateSettings
import org.example.audiocore.OutputFormat
import org.example.audiopoc.bench.BenchFixtures.awaitRenderStarted
import org.example.audiopoc.bench.BenchFixtures.spinUntil
import org.example.audiopoc.bench.BenchFixtures.tempFiles
import org.junit.After
import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File

/**
 * Every [RenderStrategy] must behave like the synchronous baseline: same
 * bytes, safe concurrent use, typed errors, and (if it claims to) real
 * cancellation that leaves no files.
 */
@RunWith(AndroidJUnit4::class)
class StrategyContractTest {
    private lateinit var dir: File
    private val strategies = allStrategies()

    @Before fun setUp() {
        val ctx = InstrumentationRegistry.getInstrumentation().targetContext
        dir = File(ctx.noBackupFilesDir, "strategy-contract").apply { deleteRecursively(); mkdirs() }
    }

    @After fun tearDown() {
        strategies.forEach { it.close() }
        dir.deleteRecursively()
    }

    @Test fun everyStrategyRendersTheSameBytesAsTheBaseline() = runBlocking {
        val track = BenchFixtures.track(dir, "src.wav", 2.0)
        track.setTrim(250uL, 1_750uL)
        // Two sections, one starting inside the trim: exercises the crossfade too.
        track.setEffectSections(
            listOf(
                EffectSection(0uL, 1_000uL, highPass = HighPassSettings(120f)),
                EffectSection(1_000uL, 2_000uL, noiseGate = NoiseGateSettings(-40f)),
            ),
        )
        val baseline = File(dir, "baseline.wav")
        track.renderToFile(baseline.path, OutputFormat.PCM24)
        for (s in strategies) {
            val out = File(dir, "out.wav")
            val info = s.render(track, out, OutputFormat.PCM24)
            assertTrue(s.name, info.frameCount == 72_000uL && info.bitsPerSample.toInt() == 24)
            assertArrayEquals(s.name, baseline.readBytes(), out.readBytes())
        }
    }

    @Test fun everyStrategyHandlesConcurrentRenders() = runBlocking {
        val track = BenchFixtures.track(dir, "src.wav", 1.0)
        val expected = File(dir, "expected.wav").also { track.renderToFile(it.path, OutputFormat.PCM16) }.readBytes()
        for (s in strategies) {
            val outs = (0 until 8).map { File(dir, "c$it.wav") }
            outs.map { o -> async(Dispatchers.Default) { s.render(track, o, OutputFormat.PCM16) } }.awaitAll()
            outs.forEach { assertArrayEquals(s.name, expected, it.readBytes()) }
        }
    }

    @Test fun everyStrategySurfacesTypedErrors() = runBlocking {
        val track = BenchFixtures.track(dir, "src.wav", 0.1)
        for (s in strategies) {
            val e = runCatching { s.render(track, File(dir, "no/such/dir/o.wav"), OutputFormat.PCM16) }.exceptionOrNull()
            assertTrue("${s.name}: $e", e is AudioException.OutputWriteFailed)
        }
    }

    @Test fun cancellableStrategiesStopTheNativeWorkAndLeaveNoFiles() = runBlocking {
        val track = BenchFixtures.track(dir, "long.wav", 60.0)
        for (s in strategies.filter { it.supportsCancellation }) {
            val out = File(dir, "cancelled.wav")
            var outcome: Throwable? = null
            val job = launch(Dispatchers.Default) {
                try {
                    s.render(track, out, OutputFormat.PCM24)
                } catch (t: Throwable) {
                    outcome = t
                    throw t
                }
            }
            awaitRenderStarted(dir, job)
            job.cancel()
            job.join()
            spinUntil(timeoutMs = 5_000) { tempFiles(dir).isEmpty() }
            assertTrue("${s.name}: $outcome", outcome is CancellationException)
            assertFalse("${s.name} wrote an output", out.exists())
        }
    }
}
