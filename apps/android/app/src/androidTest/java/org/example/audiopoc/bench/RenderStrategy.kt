package org.example.audiopoc.bench

import org.example.audiocore.AudioTrack
import org.example.audiocore.OutputFormat
import org.example.audiocore.RenderInfo
import java.io.File

/**
 * One way for Kotlin to drive a Rust render. The benchmark and the contract
 * test run every strategy in [allStrategies] on identical inputs.
 *
 * Implementations:
 * - [SyncStrategy]: blocking `renderToFile` on `Dispatchers.IO` (the baseline)
 * - `asyncStrategies()`: UniFFI async (`suspend fun`), without and with a
 *   progress listener, in AsyncStrategy.kt
 * - `engineStrategy()`: a Rust-owned worker/event loop, in EngineStrategy.kt
 */
interface RenderStrategy : AutoCloseable {
    val name: String

    /** True if cancelling [render]'s coroutine stops the native work early. */
    val supportsCancellation: Boolean

    /**
     * Renders [track]'s current edit to [output]. Safe to call concurrently.
     * If the calling coroutine is cancelled, a cancellable strategy should
     * stop the native render and throw `CancellationException`.
     */
    suspend fun render(track: AudioTrack, output: File, format: OutputFormat): RenderInfo

    override fun close() {}
}

/** Every implemented strategy. Approaches not implemented yet return null. */
fun allStrategies(): List<RenderStrategy> = listOf(SyncStrategy()) + asyncStrategies() + listOfNotNull(engineStrategy())
