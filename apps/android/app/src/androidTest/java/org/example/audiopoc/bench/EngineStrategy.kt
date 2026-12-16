package org.example.audiopoc.bench

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CompletableDeferred
import kotlinx.coroutines.NonCancellable
import kotlinx.coroutines.withContext
import org.example.audiocore.AudioEngine
import org.example.audiocore.AudioException
import org.example.audiocore.AudioTrack
import org.example.audiocore.InternalException
import org.example.audiocore.JobId
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import org.example.audiocore.RenderListener
import java.io.File
import java.util.concurrent.ConcurrentHashMap

/**
 * Approach 4: a Rust-owned event loop. Rust runs renders on its own worker
 * threads and reports outcomes through a [RenderListener] on one Rust
 * dispatcher thread. This adapter turns each job's terminal event back into
 * a suspending call.
 */
fun engineStrategy(): RenderStrategy? = EngineStrategy()

class EngineStrategy : RenderStrategy {
    override val name = "4 · Rust event loop (engine)"
    override val supportsCancellation = true

    /**
     * One deferred per job. Created by whichever side comes first: the
     * terminal event can arrive before `submitRender` has returned the id.
     */
    private val jobs = ConcurrentHashMap<JobId, CompletableDeferred<RenderInfo>>()

    private fun outcome(job: JobId) = jobs.computeIfAbsent(job) { CompletableDeferred() }

    /** Runs on the engine's dispatcher thread: completes deferreds, never blocks. */
    private val listener = object : RenderListener {
        override fun onProgress(job: JobId, framesDone: ULong, totalFrames: ULong) {}

        override fun onCompleted(job: JobId, info: RenderInfo) {
            outcome(job).complete(info)
        }

        override fun onFailed(job: JobId, error: AudioException) {
            outcome(job).completeExceptionally(error)
        }

        override fun onInternalError(job: JobId, detail: String) {
            outcome(job).completeExceptionally(InternalException(detail))
        }
    }

    private val engine = AudioEngine(listener, Runtime.getRuntime().availableProcessors().toUInt())

    override suspend fun render(track: AudioTrack, output: File, format: OutputFormat): RenderInfo {
        val job = engine.submitRender(track, output.path, format)
        val done = outcome(job)
        try {
            return done.await()
        } catch (e: CancellationException) {
            // Our coroutine was cancelled (the deferred itself never is).
            // Stop the native job and wait for its terminal event, so no
            // render is still writing when we return.
            engine.cancel(job)
            withContext(NonCancellable) { done.join() }
            throw e
        } finally {
            jobs.remove(job)
        }
    }

    /** Cancels unfinished jobs, delivers their events and stops the threads. */
    override fun close() {
        engine.shutdown()
        engine.close()
    }
}
