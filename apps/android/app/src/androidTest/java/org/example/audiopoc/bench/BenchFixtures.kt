package org.example.audiopoc.bench

import kotlinx.coroutines.Job
import org.example.audiocore.AudioTrack
import org.example.audiopoc.TestWav
import java.io.File

/** Shared inputs and probes for the strategy contract test and benchmark. */
internal object BenchFixtures {
    /** Writes a 16-bit stereo 48 kHz sine of [seconds] and loads it. */
    fun track(dir: File, name: String, seconds: Double): AudioTrack {
        val f = File(dir, name)
        TestWav.write(f, 2, 48_000, 16, TestWav.sine(440.0, 0.4, seconds, 48_000, 16))
        return AudioTrack.load(f.path)
    }

    /**
     * Render temp files in [dir] (`.<name>.tmp-…`). One exists exactly while
     * a native render is writing, so "none left" means the native work
     * stopped, whichever API started it.
     */
    fun tempFiles(dir: File): List<File> = dir.listFiles { f -> f.name.contains(".tmp-") }.orEmpty().toList()

    /** Busy-waits (sub-millisecond resolution) until [done]; fails after [timeoutMs]. */
    inline fun spinUntil(timeoutMs: Long = 30_000, done: () -> Boolean) {
        val deadline = System.nanoTime() + timeoutMs * 1_000_000
        while (!done()) {
            check(System.nanoTime() < deadline) { "timed out after $timeoutMs ms" }
            Thread.onSpinWait()
        }
    }

    /** Waits until a render under [job] has created its temp file in [dir]. */
    fun awaitRenderStarted(dir: File, job: Job) = spinUntil { tempFiles(dir).isNotEmpty() || job.isCompleted }
}
