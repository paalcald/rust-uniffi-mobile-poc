package org.example.audiopoc.bench

import android.util.Log
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.launch
import kotlinx.coroutines.runBlocking
import org.example.audiocore.OutputFormat
import org.example.audiopoc.bench.BenchFixtures.awaitRenderStarted
import org.example.audiopoc.bench.BenchFixtures.spinUntil
import org.example.audiopoc.bench.BenchFixtures.tempFiles
import org.junit.Assume.assumeTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.io.File
import java.util.Locale

/**
 * Compares the render strategies on identical work. Skipped by default; run with
 *
 *     ./gradlew connectedDebugAndroidTest \
 *         -Pandroid.testInstrumentationRunnerArguments.class=org.example.audiopoc.bench.RenderStrategyBenchmark \
 *         -Pandroid.testInstrumentationRunnerArguments.bench=true
 *
 * Results go to logcat (tag `RenderBench`) and to
 * `noBackupFilesDir/bench/results.md` on the device.
 *
 * Scenarios:
 * - **overhead**: 200 sequential renders of 10 ms of audio. Mostly the cost
 *   of crossing the boundary and dispatching, not DSP.
 * - **full**: a 60 s stereo render (work-dominated).
 * - **concurrent**: 16 renders of 10 s started at once (wall time).
 * - **cancel → stop**: start a 60 s render, cancel it, then measure until the
 *   coroutine completes *and* the native render has stopped (its temp file is
 *   gone). A strategy that can't cancel runs to the end.
 */
@RunWith(AndroidJUnit4::class)
class RenderStrategyBenchmark {
    private val ctx = InstrumentationRegistry.getInstrumentation().targetContext
    private val dir = File(ctx.noBackupFilesDir, "bench").apply { mkdirs() }

    @Test fun compareStrategies() = runBlocking {
        assumeTrue("pass -e bench true", InstrumentationRegistry.getArguments().getString("bench") == "true")
        val tiny = BenchFixtures.track(dir, "tiny.wav", 0.010)
        val ten = BenchFixtures.track(dir, "ten.wav", 10.0)
        val long = BenchFixtures.track(dir, "long.wav", 60.0)
        val fmt = OutputFormat.PCM16
        val rows = mutableListOf<String>()

        for (s in allStrategies()) {
            s.use {
                val out = File(dir, "o.wav")
                repeat(20) { s.render(tiny, out, fmt) } // warm-up
                val overhead = List(200) { timeUs { s.render(tiny, out, fmt) } }.sorted()

                s.render(long, out, fmt) // warm-up
                val full = List(7) { timeUs { s.render(long, out, fmt) } / 1000.0 }.sorted()

                val concurrent = List(3) {
                    timeUs {
                        (0 until 16).map { i ->
                            async(Dispatchers.Default) { s.render(ten, File(dir, "c$i.wav"), fmt) }
                        }.awaitAll()
                    } / 1000.0
                }.sorted()

                val cancel = List(5) {
                    val job = launch(Dispatchers.Default) { runCatching { s.render(long, File(dir, "x.wav"), fmt) } }
                    awaitRenderStarted(dir, job)
                    val t0 = System.nanoTime()
                    job.cancel()
                    job.join()
                    spinUntil { tempFiles(dir).isEmpty() }
                    (System.nanoTime() - t0) / 1e6
                }.sorted()

                rows += String.format(
                    Locale.ROOT,
                    "| %s | %.0f µs | %.0f µs | %.1f ms | %.1f ms | %.2f ms%s |",
                    s.name, overhead[100].toDouble(), overhead[190].toDouble(), full[3], concurrent[1], cancel[2],
                    if (s.supportsCancellation) "" else " (no cancel: runs to end)",
                )
            }
        }

        val table = listOf(
            "| Strategy | overhead p50 | overhead p95 | full 60 s | 16 × 10 s concurrent | cancel → stop |",
            "|---|---|---|---|---|---|",
        ) + rows
        table.forEach { Log.i("RenderBench", it) }
        File(dir, "results.md").writeText(table.joinToString("\n") + "\n")
    }

    private inline fun timeUs(block: () -> Unit): Long {
        val t0 = System.nanoTime()
        block()
        return (System.nanoTime() - t0) / 1000
    }
}
